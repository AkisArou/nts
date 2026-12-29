#!/usr/bin/env node
import {exitCommand,isCommandExit,registerCommandCloser} from '../differential/command-entry/main.ts';
// `cargo test --workspace --no-fail-fast`, with the test binaries run at once.
//
//   node tooling/gate/tests.mjs          (the gate's `tests` step)
//
// cargo builds every test binary in parallel and then runs them **one after
// another**: 173 of them in 315 s, of which the nts-cli unit binary alone is
// 120 s (one test in it, `apple_surface::the_platform_packages_typecheck`, was
// 135 s by itself; it is now one test per platform). Run side by side they
// take about as long as the slowest.
//
// **How each binary is run is cargo's, not this file's.** The first pass is
// cargo itself -- the same `cargo test --workspace --no-fail-fast` -- with
// `CARGO_TARGET_<host>_RUNNER` pointing at a recorder: cargo compiles
// everything, runs the doctests in its own first-pass lifetime, and for
// every test binary calls the recorder with the exact argv, working directory
// and environment it would have run it with. The recorder writes those down
// and exits 0. The second pass replays every recording, several at once. So the
// working directory (the package root), CARGO_MANIFEST_DIR, CARGO_PKG_*, the
// library path and every other variable a test can read are cargo's own, and a
// new one cargo adds next year comes along without anyone noticing.
//
// The verdict fails closed: the first pass must exit 0 (a compile error or a
// failing doctest fails it), at least one binary must have been recorded, and
// every replayed binary must exit 0. A binary that crashes or is killed fails.
// Only then are obsolete test executables pruned. test-profile.ts owns the
// incremental nts-dev build for this route and every other test route.
//

import { spawn, spawnSync } from "node:child_process";
import { chmodSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { cpus, tmpdir } from "node:os";
import { dirname, isAbsolute, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { longestFirst, recordCosts } from "./costs.mjs";
import { pruneTestArtifacts } from "./test-artifacts.ts";
import { TestScratch,createTestScratchRoot,verifyTestScratchRoot } from "./test-scratch.ts";
import { exitAfterOutput } from "../differential/command-entry/main.ts";
import {assertTestLayout} from './test-layout.ts';
import {readTestArtifactTargets,readTestBuildStatus} from './rust-test-artifacts.ts';
import {pinWorkspaceTestCompiler,publishWorkspaceTestPin,testInvocation} from './test-profile.ts';
import {assignOwnedValues} from './environment-values.ts';
import {cargoConfiguration} from './cargo.ts';
import {DIAGNOSTIC_ONLY_PREFIX,DiskFullError,ToolingInstrumentError,diskFull,publishToolingFailure,readStepInstrument} from './step-result.ts';
import {joinedThen,producer} from './producer-stop.ts';
import {RUST_TEST_COMMON,RUST_TEST_NATIVE} from './narrowed-steps.ts';
import {rustTestCommands,writeRustTestObservations} from './rust-test-measurement.ts';
import {RUST_TEST_INSTRUMENTS,rustTestInstruments} from './rust-test-instruments.ts';

/** A report this run cannot read. A full disk keeps its own kind, which its
 * owner retries, rather than holding the step as a setup failure.
 * @param {unknown} error */
function setupFailure(error){return diskFull(error)?new DiskFullError(error):new ToolingInstrumentError('tooling-setup','Rust test artifacts: '+String(error),{cause:error});}

/** @param {string} text */
function replayDiagnostic(text){return text.split('\n').map(line=>DIAGNOSTIC_ONLY_PREFIX+line).join('\n');}

// Clip wide command lines individually so the linker's stderr can follow.
const CARGO_FAILURE_LINE_BYTES = 2048;
// Limit each rustc diagnostic so later errors and Cargo summaries fit.
const CARGO_DIAGNOSTIC_CONTINUATIONS = 40;
// Keep the report at the same line budget as the former summary filter.
const CARGO_FAILURE_LINES = 60;

/** @param {string} out */
function cargoFailureReport(out) {
  const lines = out.split('\n');
  const isSummary = /^(error|NOT MEASURED|warning: unused|test .* FAILED|failures:|---- |test result:)/;
  // Reserve the original one-line report before spending space on continuations.
  let summaryCount = 0;
  for (const [index, line] of lines.entries()) {
    if (line.startsWith(DIAGNOSTIC_ONLY_PREFIX))
      throw new Error(`Cargo failure output line ${index + 1} begins with reserved marker ${DIAGNOSTIC_ONLY_PREFIX.trimEnd()}`);
    if (isSummary.test(line)) summaryCount++;
  }
  let summarySpace = Math.min(CARGO_FAILURE_LINES, summaryCount);
  let diagnosticSpace = CARGO_FAILURE_LINES - summarySpace;
  const kept = [];
  let continuations;
  let lastDiagnostic;
  for (const line of lines) {
    if (isSummary.test(line)) {
      if (summarySpace === 0) break;
      summarySpace--;
      kept.push(line);
      continuations = /^error(?:\[[^\]]+\])?:/.test(line) ? 0 : undefined;
      continue;
    }
    if (!/^[ \t]/.test(line)) continuations = undefined;
    if (continuations === undefined || continuations > CARGO_DIAGNOSTIC_CONTINUATIONS) continue;
    if (diagnosticSpace === 0) {
      // Spend the last diagnostic slot on the marker, keeping every summary.
      if (lastDiagnostic !== undefined) kept[lastDiagnostic] = DIAGNOSTIC_ONLY_PREFIX + '... [remaining Cargo diagnostic lines omitted]';
      lastDiagnostic = undefined;
      continue;
    }
    let entry = DIAGNOSTIC_ONLY_PREFIX + (continuations === CARGO_DIAGNOSTIC_CONTINUATIONS
      ? '... [remaining rustc diagnostic lines omitted]' : line);
    diagnosticSpace--;
    continuations++;
    if (Buffer.byteLength(entry) > CARGO_FAILURE_LINE_BYTES) {
      const marker = ' ... [line truncated]';
      const prefix = Buffer.alloc(CARGO_FAILURE_LINE_BYTES - Buffer.byteLength(marker));
      const count = prefix.write(entry);
      entry = prefix.toString('utf8', 0, count) + marker;
    }
    lastDiagnostic = kept.length;
    kept.push(entry);
  }
  return kept.join('\n');
}

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const nativeTail=process.argv.includes('--native-tail');
const measurementRun=nativeTail&&process.env.NTS_GATE_STEP==='tests'?process.env.NTS_GATE_RUN_DIR:undefined;
const rustTestCommand=rustTestCommands(Boolean(measurementRun));
/** @type {import('./step-scheduling.ts').RustTestSample[]} */
const measurements=[];
/** @type {import('./step-scheduling.ts').RustTestObservation['width']} */
let replayWidth;
const publishMeasurements=()=>{
  if(measurementRun)try{writeRustTestObservations(measurementRun,{units:measurements,width:replayWidth});}
  catch(error){
    if(isCommandExit(error))throw error;
    const reason='Rust test scheduling history unwritten: '+String(error);
    console.error(replayDiagnostic(reason));
  }
};
/** @param {ReturnType<typeof rustTestCommand>} invocation @param {boolean} passed */
const retainMeasurement=(invocation,passed)=>{
  const measured=invocation.finish(passed);
  if(measured)measurements.push(measured);
};
const cargoGuard=cargoConfiguration([ROOT],process.env);
registerCommandCloser('Cargo configuration through Rust test replay',{close:()=>cargoGuard.verify()});
try {
  const layout=assertTestLayout(ROOT);
  console.log(`  Rust integration layout: ${layout.harnesses.length} checked harnesses`);
} catch(error) {if(isCommandExit(error))throw error;
  console.log(`  NOT MEASURED: Rust integration layout: ${String(error)}`);
  exitCommand(2);
}
const jobs = measurementRun ? process.env.NTS_GATE_JOBS : process.env.NTS_TESTS_JOBS ?? process.env.NTS_GATE_JOBS;
const JOBS = Math.max(1, Number(jobs ?? Math.min(8, cpus().length)));
const TEST_OWNER = fileURLToPath(new URL("./test-profile.ts", import.meta.url));
const testBuild=testInvocation('workspace',[],process.env,ROOT);
const {profileDirectory}=testBuild,workspaceCompiler=process.env.NTS_BIN===undefined;
const workRoot=createTestScratchRoot(process.env.TMPDIR??tmpdir(),'nts-tests-'),work=workRoot.path;
registerCommandCloser('scratch gate/tests.mjs',{close:()=>{verifyTestScratchRoot(workRoot.receipt);rmSync(work,{recursive:true,force:true});}});

const host = /^host: (.+)$/m.exec(spawnSync("rustc", ["-vV"], { encoding: "utf8" }).stdout ?? "")?.[1];
if (!host) {
  console.log("  NOT MEASURED: `rustc -vV` names no host triple, so no runner can be set");
  exitCommand(2);
}
const runnerVar = `CARGO_TARGET_${host.toUpperCase().replace(/[-.]/g, "_")}_RUNNER`;
if (process.env[runnerVar]) {
  console.log(`  NOT MEASURED: ${runnerVar} is already set (${process.env[runnerVar]}); this step would replace it`);
  exitCommand(2);
}

// The recorder: one JSON file per call, numbered in the order cargo made them.
const recorder = join(work, "record.sh");
const calls = join(work, "calls");
mkdirSync(calls);
const shellQuote=(/** @type {string} */ value)=>"'"+value.replaceAll("'","'\\''")+"'";
writeFileSync(recorder, `#!/bin/sh
profile=${shellQuote(profileDirectory)}
calls=${shellQuote(calls)}
# Cargo also gives rustdoc this runner. Its temporary executables disappear
# when rustdoc returns, so run those now; only profile-owned artifacts replay.
case "$1" in "$profile/"*) ;; *)
  exec "$@" ;; esac
n=$(mktemp "$calls/call-XXXXXXXX")
node -e 'const fs=require("fs");fs.writeFileSync(process.argv[1], JSON.stringify({at: process.hrtime.bigint().toString(), cwd: process.cwd(), argv: process.argv.slice(2), env: process.env}))' "$n" "$@"
`);
chmodSync(recorder, 0o755);

const started = Date.now();
// Cargo's artifact report names each binary's target: the replay and its
// recorded costs are keyed by the target's root source.
const artifactFile=join(work,'artifacts.json');
const ownerArgs=['--artifacts',artifactFile,...(workspaceCompiler?['--workspace-replay-compiler']:[]),"workspace"];
const workspace=rustTestCommand(RUST_TEST_COMMON,process.execPath,[TEST_OWNER,...ownerArgs],{...process.env,[runnerVar]:recorder});
// This command's signal or failure reaches the Cargo build and its doctests,
// and its drain joins them within its bound (producer-stop.ts). Stopped, the
// build's result is never read on: the drain ends the process.
/** @type {()=>Promise<{status:number|null;signal:NodeJS.Signals|null;stdout:string;stderr:string}>} */
const workspaceBuild=()=>new Promise((resolve)=>{
  const child=spawn(workspace.command,workspace.args,{cwd:ROOT,env:workspace.env,stdio:['ignore','pipe','pipe']});
  const build=producer(child,'Rust test build');
  let stopped=false,settled=false,stdout='',stderr='';
  const unregister=registerCommandCloser('Rust test build',{
    cancel:(reason)=>{stopped=true;build.stop(reason.kind==='signal'?reason.signal:'SIGTERM');},
    close:()=>joinedThen(build),
  });
  /** @type {(status:number|null,signal:NodeJS.Signals|null)=>void} */
  const ended=(status,signal)=>{
    if(settled)return;settled=true;
    if(stopped)return;
    unregister();resolve({status,signal,stdout,stderr});
  };
  child.stdout?.setEncoding('utf8').on('data',(chunk)=>{stdout+=chunk;});
  child.stderr?.setEncoding('utf8').on('data',(chunk)=>{stderr+=chunk;});
  child.once('error',(error)=>{stderr+=`error: ${error.message}\n`;ended(null,null);});
  child.once('close',ended);
});
const first=await workspaceBuild();
retainMeasurement(workspace,first.status===0);
publishMeasurements();
const firstOut = `${first.stdout ?? ""}${first.stderr ?? ""}`;
// A build its disk stopped (ENOSPC, published by its owner as disk-full)
// emitted no Cargo artifact. Preserve that receipt before a missing artifact
// can replace its cause.
const buildInstrument=process.env.NTS_GATE_STEP_RESULT&&process.env.NTS_GATE_STEP&&process.env.NTS_GATE_STEP_ATTEMPT
  ?readStepInstrument(process.env.NTS_GATE_STEP_RESULT,process.env.NTS_GATE_STEP,process.env.NTS_GATE_STEP_ATTEMPT):undefined;
if(buildInstrument?.kind==='disk-full'){
  console.error(firstOut);exitCommand(2);
}
let cargoStatus=first.status;
/** @type {ToolingInstrumentError|undefined} */
let unreported;
try{cargoStatus=readTestBuildStatus(artifactFile);}
catch(error){if(isCommandExit(error))throw error;unreported=setupFailure(error);}
if(cargoStatus!==0){
  // A compile error, or a doctest that failed: cargo's own output says which.
  console.log(cargoFailureReport(firstOut));
  console.log(`  test-profile workspace (building, doctests, recording) exited ${cargoStatus??first.signal}`);
  if(unreported)console.error('NOT MEASURED: '+unreported.message);
  exitCommand(1);
}
if(unreported){publishToolingFailure(unreported);console.error('NOT MEASURED: '+unreported.message);exitCommand(2);}
const recorded = readdirSync(calls)
  .map((f) => JSON.parse(readFileSync(join(calls, f), "utf8")))
  .sort((a, b) => (BigInt(a.at) < BigInt(b.at) ? -1 : 1));
for (const r of recorded) delete r.env[runnerVar];
const compiled = (Date.now() - started) / 1000;

if (first.status !== 0) {
  console.log(cargoFailureReport(firstOut));
  console.log(`  test-profile workspace (building, doctests, recording) exited ${first.status ?? first.signal}`);
  exitCommand(1);
}
const doctests = (firstOut.match(/^\s+Doc-tests /gm) ?? []).length;
if (recorded.length === 0) {
  console.log(`  NOT MEASURED: cargo ran no test binary through ${runnerVar}, so nothing was tested`);
  exitCommand(1);
}
if(workspaceCompiler){
  const pin=pinWorkspaceTestCompiler(testBuild,artifactFile);
  registerCommandCloser('workspace test compiler pin',{close:()=>pin.release()});
  if(process.env.NTS_GATE_RUN_DIR&&process.env.NTS_GATE_STEP)
    publishWorkspaceTestPin(process.env.NTS_GATE_RUN_DIR,process.env.NTS_GATE_STEP,testBuild,pin);
  const values={NTS_BIN:pin.paths.nts};
  assignOwnedValues(process.env,values);
  for(const entry of recorded)assignOwnedValues(entry.env,values);
}
/** @type {ReturnType<typeof readTestArtifactTargets>|undefined} */
let artifactTargets;
try{artifactTargets=readTestArtifactTargets(artifactFile,ROOT);}
catch(error){if(isCommandExit(error))throw error;throw setupFailure(error);}

const name = (r) => artifactTargets?.get(r.argv[0])?.source ?? `${r.cwd.replace(`${ROOT}/`, "")} ${r.argv[0].split("/").pop()}`;
const keyed = new Map(recorded.map((r) => [name(r), r]));
const queue = longestFirst("tests", [...keyed.keys()], () => "/nonexistent");
const results = new Map();
const cost = {};
let next = 0;
let active=0,peakActive=0;
/** Replays whose Cargo configuration changed under them. @type {string[]} */
const setupProblems=[];
// A signal or failure of this command ends its replays: each running binary
// is sent the signal and joined before the scratch it writes is removed (its
// closer is registered earlier, so it drains later). No replay starts once it stops.
// One not closed within its bound is killed, and the drain fails naming it.
/** @type {Map<import('node:child_process').ChildProcess,{producer:import('./producer-stop.ts').Producer;closed:Promise<void>}>} */
const replays=new Map();
/** @type {NodeJS.Signals|undefined} */
let replayStop;
registerCommandCloser('Rust test replays',{
  cancel:(reason)=>{replayStop=reason.kind==='signal'?reason.signal:'SIGTERM';for(const replay of replays.values())replay.producer.stop(replayStop);},
  close:async()=>{
    // A killed replay's close may never come: it is not waited for.
    const joins=await Promise.allSettled([...replays.values()].map(async replay=>{
      await joinedThen(replay.producer);
      await replay.closed;
    }));
    const problems=joins.flatMap(join=>join.status==='rejected'?[String(join.reason)]:[]);
    if(problems.length)throw Error(problems.join('\n'));
  },
});
/** @type {(key:string)=>Promise<void>} */
const runOne = (key) =>
  new Promise((done) => {
    // Stopped: this replay never starts, and the process exits once its drain ends.
    if(replayStop)return;
    const r = keyed.get(key);
    const target=artifactTargets?.get(r.argv[0]);
    if(artifactTargets&&!target)throw setupFailure('Cargo named no target for '+r.argv[0]);
    const began = Date.now();
    const scratch = new TestScratch(join(work, "scratch"), r.argv[0]);
    // Cargo's recorded environment can include rustup's selected toolchain.
    // The incoming caller environment owns the override check.
    const replayCargoGuard=cargoConfiguration([ROOT,r.cwd,scratch.path],process.env);
    const replayEnvironment=scratch.environment(r.env);
    const instruments=join(work,'instruments',String(recorded.indexOf(r)));
    mkdirSync(instruments,{recursive:true});
    assignOwnedValues(replayEnvironment,{[RUST_TEST_INSTRUMENTS]:instruments});
    const invocation=rustTestCommand(key,r.argv[0],r.argv.slice(1),replayEnvironment);
    const child = spawn(invocation.command,invocation.args,{cwd:r.cwd,env:invocation.env,stdio:["ignore","pipe","pipe"]});
    /** @type {()=>void} */
    let joined=()=>{};
    replays.set(child,{producer:producer(child,'Rust test replay '+r.argv[0]),closed:new Promise(resolve=>{joined=resolve;})});
    child.once('spawn',()=>{active++;peakActive=Math.max(peakActive,active);});
    if(!child.stdout||!child.stderr)throw setupFailure('replay output pipes unavailable');
    let out = "";
    child.stdout.on("data", (c) => (out += c));
    child.stderr.on("data", (c) => (out += c));
    child.on("error", (e) => { out += `error: ${e.message}\n`; });
    child.on("close", (status, signal) => {try{replayClosed(status,signal);}finally{replays.delete(child);joined();}});
    /** @type {(status:number|null,signal:NodeJS.Signals|null)=>void} */
    const replayClosed=(status,signal)=>{
      if(child.pid!==undefined)active--;
      /** @type {string[]} */
      const problems=[];
      /** @type {ReturnType<typeof rustTestInstruments>} */
      let instrument;
      try{instrument=rustTestInstruments(instruments,status,out);}
      catch(error){
        if(isCommandExit(error))throw error;
        out+='error: read Rust test instrument reports: '+String(error)+'\n';
      }
      const instrumentOnly=instrument?.completedFailures===0;
      cost[key] = (Date.now() - began) / 1000;
      try{replayCargoGuard.verify();}catch(error){
        if(isCommandExit(error))throw error;
        const failure=error instanceof ToolingInstrumentError?error:new ToolingInstrumentError('tooling-setup',String(error),{cause:error});
        problems.push(failure.message);status=2;
      }
      setupProblems.push(...problems);
      const leftovers = scratch.finish();
      if (leftovers.length) out += `error: test scratch leaked by ${key} (removed):\n${leftovers.join(", ")}\n`;
      retainMeasurement(invocation,status===0&&!leftovers.length&&!problems.length);
      results.set(key, { status: leftovers.length ? 1 : status, signal, out, problems, seconds: cost[key], instrumentOnly: instrumentOnly&&!leftovers.length, unmeasured: instrument?.cases??[] });
      done();
    };
  });
const plannedWidth=Math.min(JOBS,queue.length);
await Promise.all(Array.from({ length: plannedWidth }, async () => {
  while (next < queue.length) await runOne(queue[next++]);
}));
if(peakActive>0)replayWidth={planned:plannedWidth,achieved:peakActive};

let passed = 0, failed = 0, ignored = 0;
let completedRed=false;
const bad = [];
/** @type {string[]} */
const instrumentFailures=[];
for (const r of recorded) {
  const key = name(r);
  const res = results.get(key);
  for (const m of res.out.matchAll(/^test result: \w+\. (\d+) passed; (\d+) failed; (\d+) ignored/gm)) {
    passed += Number(m[1]); failed += Number(m[2]); ignored += Number(m[3]);
  }
  for(const report of res.unmeasured??[]){
    failed--;
    instrumentFailures.push(`${key} ${report.name}: ${report.reason}`);
  }
  if (res.status !== 0 && !res.instrumentOnly) {
    bad.push({ key, res });
    completedRed ||= !res.problems.length;
  }
}
completedRed ||= failed>0;
for (const r of recorded){
  const key=name(r),res=results.get(key);
  if(res.status!==0){
    console.log(`  ---- ${key}: ${res.error ?? (res.signal ? `killed by ${res.signal}` : `exit ${res.status}`)}`);
    /** @type {Set<string>} */
    const diagnosticCases=new Set();
    if(completedRed)for(const report of res.unmeasured??[])diagnosticCases.add(report.name);
    console.log(failureReport(res.out,diagnosticCases).join("\n"));
  }
  for(const problem of res.problems){
    const reason='NOT MEASURED: '+problem;
    console.log(completedRed?replayDiagnostic(reason):reason);
  }
}
/**
 * What a failed binary said about why: each failing test's whole block,
 * `---- name stdout ----` up to the next block or the summary, then any line
 * that names a failure outside one (a crash, `error:`), bounded.
 *
 * **Blocks, not a pattern for the panic line.** The filter this replaces kept
 * `thread '.*' panicked`, and Rust now prints `thread 'name' (3003478)
 * panicked at`, so the line never matched -- and the message, on the lines
 * after it, was never kept by any pattern. Every red test in the gate came
 * with its name and no reason (2026-10-21, twice in one afternoon).
 */
function failureReport(out, /** @type {ReadonlySet<string>} */ diagnosticCases) {
  const lines = out.split("\n");
  const kept = [];
  let inBlock = false;
  let diagnosticBlock = false;
  for (const line of lines) {
    if(/^---- .* ----$/.test(line)){
      const block=/^---- (.*) (?:stdout|stderr) ----$/.exec(line);
      inBlock=true;
      diagnosticBlock=block!==null&&diagnosticCases.has(block[1]??"");
    }else if (/^(failures:|test result:)/.test(line)){
      inBlock=false;
      diagnosticBlock=false;
    }
    if (inBlock || /^(test .* FAILED|error|NOT MEASURED:)/.test(line))
      kept.push((diagnosticBlock?DIAGNOSTIC_ONLY_PREFIX:"")+`    ${line}`);
  }
  return kept.length <= 80 ? kept : [...kept.slice(0, 80), `... ${kept.length - 80} more line(s) in the step's log`];
}

const slowest = [...results].sort(([, a], [, b]) => (b.seconds ?? 0) - (a.seconds ?? 0)).slice(0, 3)
  .map(([k, v]) => `${k.split(" ").pop()} ${Math.round(v.seconds ?? 0)}s`).join(", ");
console.log(`  ${recorded.length} test binaries, ${doctests} doctest crate(s): ${passed} passed, ${failed} failed, ${ignored} ignored` +
  (instrumentFailures.length?`, ${instrumentFailures.length} not measured`:"") +
  ` (build and doctests ${Math.round(compiled)} s, binaries ${Math.round((Date.now() - started) / 1000 - compiled)} s at ${JOBS} at once; slowest ${slowest})`);
publishMeasurements();
recordCosts("tests",cost,completedRed?error=>console.error(replayDiagnostic('Rust test scheduling cache unwritten: '+String(error))):undefined);
if (!bad.length && !instrumentFailures.length) {
  const pruned = pruneTestArtifacts(recorded.map((r) => r.argv[0]));
  console.log(`  test cache: removed ${pruned.binaries} obsolete executable(s), ${(pruned.bytes / 2 ** 30).toFixed(2)} GiB; current run kept`);
}
// An instrument abort is not a product verdict. A real replay failure,
// including one from a different case in the same binary, still wins.
if(instrumentFailures.length&&!completedRed){
  publishToolingFailure(new ToolingInstrumentError('tooling-setup',[...instrumentFailures,...setupProblems].join('\n')));
  exitCommand(2);
}
// A replay whose setup changed cannot judge the product, or erase a completed failed assertion.
if(setupProblems.length&&!completedRed)publishToolingFailure(new ToolingInstrumentError('tooling-setup',setupProblems.join('\n')));
if(nativeTail&&!setupProblems.length&&!bad.length){
  const native=rustTestCommand(RUST_TEST_NATIVE,'bash',[fileURLToPath(new URL('../conformance/c-tests.sh',import.meta.url))],process.env);
  const result=spawnSync(native.command,native.args,{cwd:ROOT,env:native.env,stdio:'inherit'});
  retainMeasurement(native,result.status===0);
  publishMeasurements();
  if(result.error)throw result.error;
  if(result.status!==0)exitAfterOutput(result.status??1);
}
exitAfterOutput(completedRed?1:setupProblems.length?2:bad.length === 0 ? 0 : 1);
