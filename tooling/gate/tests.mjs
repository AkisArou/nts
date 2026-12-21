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
// **The landing runs only the targets a change reaches.** It names them in
// NTS_RUST_TARGETS, one target's root source per line (owed.mjs's
// `rustOwed`), and only its code sets it. The build stays the workspace's:
// a subset of packages would unify Cargo features differently and build a
// second copy of the shared crates, while the workspace build recompiles only
// what changed. The replay then runs only the binaries whose Cargo target is
// named; a named target with no binary is a stale list, never a pass. A
// narrowed run prunes nothing.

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
import {fileObserverArguments,prepareFileObserver,readFileObservation} from './file-input-observer.ts';
import {publishInputTrace,readTestArtifactTargets,readTestBuildStatus,readDoctestCalls,writeFailedReplayTargets} from './rust-test-inputs.ts';
import {pinWorkspaceTestCompiler,publishWorkspaceTestPin,testInvocation} from './test-profile.ts';
import {assignOwnedValues} from './environment-values.ts';
import {cargoConfiguration} from './cargo.ts';
import {DIAGNOSTIC_ONLY_PREFIX,ToolingInstrumentError,publishStepInstrument,publishToolingFailure,readStepInstrument} from './step-result.ts';
import {durableRecord} from './durable-record.ts';
import {prepareRustTestExecution} from './rust-test-execution.ts';
import {prepareObserverImageReader,observerImageSession} from './file-input-observer-session.ts';
import {createHash} from 'node:crypto';
import {narrowReplay,owedRustTargets} from './rust-target-reach.ts';
import {RUST_TEST_COMMON,RUST_TEST_NATIVE} from './narrowed-steps.ts';
import {rustTestCommands,writeRustTestObservations} from './rust-test-measurement.ts';
import {RUST_TEST_INSTRUMENTS,rustTestInstruments} from './rust-test-instruments.ts';

/** @param {unknown} error */
function traceFailure(error){return new ToolingInstrumentError('tooling-setup','Rust test inputs: '+String(error),{cause:error});}

/** @param {string} text */
function replayDiagnostic(text){return text.split('\n').map(line=>DIAGNOSTIC_ONLY_PREFIX+line).join('\n');}

// Clip wide command lines individually so the linker's stderr can follow.
const CARGO_FAILURE_LINE_BYTES = 2048;
// Limit each rustc diagnostic so later errors and Cargo summaries fit.
const CARGO_DIAGNOSTIC_CONTINUATIONS = 40;
// Keep the report at the same line budget as the former summary filter.
const CARGO_FAILURE_LINES = 60;

/** @param {string} out @param {boolean} cargoStatusKnown */
function cargoFailureReport(out, cargoStatusKnown) {
  const lines = out.split('\n');
  const isSummary = cargoStatusKnown
    ? /^(error|NOT MEASURED|warning: unused|test .* FAILED|failures:|---- |test result:)/
    : /^(error|warning: unused|test .* FAILED|failures:|---- )/;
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
const traceDirectory=process.env.NTS_RUST_INPUT_TRACE;
/** @type {ReturnType<typeof prepareFileObserver>|undefined} */
let fileObserver;
/** @type {ReturnType<typeof prepareObserverImageReader>|undefined} */
let imageReader;
try{
  if(traceDirectory&&!isAbsolute(traceDirectory))throw Error('trace destination must be absolute');
  if(traceDirectory){mkdirSync(traceDirectory,{recursive:true});fileObserver=prepareFileObserver(join(traceDirectory,'observer'),process.env);
    imageReader=prepareObserverImageReader();fileObserver.receipt.imageReader=imageReader.recipe;
    durableRecord(join(traceDirectory,'observer-receipt.json'),fileObserver.receipt);}
}catch(error){if(isCommandExit(error))throw error;throw traceFailure(error);}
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
// Independent post-run derivation needs the original call inventory after
// command scratch has drained, including an explicitly empty inventory.
const doctestCalls=traceDirectory?join(traceDirectory,"doctest-calls"):undefined;
if(doctestCalls)mkdirSync(doctestCalls);
const CALL_RECORDER=fileURLToPath(new URL("./rust-test-inputs.ts",import.meta.url));
const shellQuote=(/** @type {string} */ value)=>"'"+value.replaceAll("'","'\\''")+"'";
writeFileSync(recorder, `#!/bin/sh
profile=${shellQuote(profileDirectory)}
calls=${shellQuote(calls)}
# Cargo also gives rustdoc this runner. Its temporary executables disappear
# when rustdoc returns, so run those now; only profile-owned artifacts replay.
case "$1" in "$profile/"*) ;; *)
  ${doctestCalls&&fileObserver?`node ${shellQuote(CALL_RECORDER)} --record-doctest-call ${shellQuote(doctestCalls)} ${shellQuote(fileObserver.executable)} "$$" "$@" || exit 2`:""}
  exec "$@" ;; esac
n=$(mktemp "$calls/call-XXXXXXXX")
node -e 'const fs=require("fs");fs.writeFileSync(process.argv[1], JSON.stringify({at: process.hrtime.bigint().toString(), cwd: process.cwd(), argv: process.argv.slice(2), env: process.env}))' "$n" "$@"
`);
chmodSync(recorder, 0o755);

/** The targets the landing narrowed this run to, by root source. */
/** @type {Set<string>|undefined} */
let owedTargets;
try{owedTargets=owedRustTargets(process.env.NTS_RUST_TARGETS);}
catch(error){if(isCommandExit(error))throw error;console.log('  NOT MEASURED: '+String(error));exitCommand(2);}
const started = Date.now();
// Cargo's artifact report names each binary's target: the replay and its
// recorded costs are keyed by the target's root source, which the landing
// reads to estimate a narrowed run.
const artifactFile=traceDirectory?join(traceDirectory,'artifacts.json'):join(work,'artifacts.json');
const ownerArgs=['--artifacts',artifactFile,...(workspaceCompiler?['--workspace-replay-compiler']:[]),"workspace"];
const cargoTrace=traceDirectory?join(traceDirectory,'cargo.raw.gz'):undefined;
const cargoImageSession=cargoTrace&&imageReader&&fileObserver?observerImageSession(imageReader,fileObserver.receipt,join(traceDirectory,'cargo.image-reader.log'),process.env):undefined;
const cargoStdio=/** @type {import('node:child_process').StdioOptions} */(cargoImageSession?['ignore','pipe','pipe',cargoImageSession.input,cargoImageSession.output]:['ignore','pipe','pipe']);
const workspace=rustTestCommand(RUST_TEST_COMMON,fileObserver?.executable??process.execPath,
  cargoTrace?(cargoImageSession?cargoImageSession.arguments(cargoTrace,process.execPath,[TEST_OWNER,...ownerArgs]):fileObserverArguments(cargoTrace,process.execPath,[TEST_OWNER,...ownerArgs])):[TEST_OWNER,...ownerArgs],
  {...process.env,[runnerVar]:recorder});
const first = spawnSync(workspace.command,workspace.args, {
  cwd: ROOT,
  env: workspace.env,
  encoding: "utf8",
  maxBuffer: 1 << 28,
  stdio:cargoStdio,
});
retainMeasurement(workspace,first.status===0);
publishMeasurements();
/** @type {unknown} */
let cargoImageFailure;
try{await cargoImageSession?.finish();}catch(error){if(isCommandExit(error))throw error;cargoImageFailure=error;}
const firstOut = `${first.stdout ?? ""}${first.stderr ?? ""}`;
// A build its disk stopped (ENOSPC, published by its owner as disk-full)
// emitted no Cargo artifact. Preserve that receipt before a missing artifact
// or observer stream can replace its cause.
const buildInstrument=process.env.NTS_GATE_STEP_RESULT&&process.env.NTS_GATE_STEP&&process.env.NTS_GATE_STEP_ATTEMPT
  ?readStepInstrument(process.env.NTS_GATE_STEP_RESULT,process.env.NTS_GATE_STEP,process.env.NTS_GATE_STEP_ATTEMPT):undefined;
if(buildInstrument?.kind==='disk-full'){
  console.error(firstOut);exitCommand(2);
}
/** @type {ToolingInstrumentError|undefined} */
let cargoTraceFailure=cargoImageFailure?traceFailure(cargoImageFailure):undefined;
if(cargoTrace){
  try{await publishInputTrace({raw:cargoTrace,output:join(dirname(cargoTrace),'cargo.index.jsonl.gz'),cwd:ROOT,root:ROOT,observer:fileObserver?.receipt,doctestCalls:doctestCalls?readDoctestCalls(doctestCalls):[]});}
  catch(error){if(isCommandExit(error))throw error;cargoTraceFailure=traceFailure(error);}
}
let cargoStatus=first.status,cargoStatusKnown=!cargoTrace;
if(artifactFile)try{cargoStatus=readTestBuildStatus(artifactFile);cargoStatusKnown=true;}
catch(error){if(isCommandExit(error))throw error;cargoTraceFailure??=traceFailure(error);}
if(cargoStatusKnown&&cargoStatus!==0){
  // The first pass executes real doctests. Its owner's Cargo status is product
  // evidence even when the separate filesystem census could not complete.
  console.log(cargoFailureReport(firstOut, true));
  console.log(`  test-profile workspace (building, doctests, recording) exited ${cargoStatus??first.signal}`);
  if(cargoTraceFailure)console.error('NOT MEASURED: '+cargoTraceFailure.message);
  exitCommand(1);
}
if(cargoTraceFailure){publishToolingFailure(cargoTraceFailure);console.error('NOT MEASURED: '+cargoTraceFailure.message);exitCommand(2);}
const recorded = readdirSync(calls)
  .map((f) => JSON.parse(readFileSync(join(calls, f), "utf8")))
  .sort((a, b) => (BigInt(a.at) < BigInt(b.at) ? -1 : 1));
for (const r of recorded) delete r.env[runnerVar];
const compiled = (Date.now() - started) / 1000;

if (first.status !== 0) {
  // A compile error, or a doctest that failed: cargo's own output says which.
  console.log(cargoFailureReport(firstOut, false));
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
try{artifactTargets=artifactFile?readTestArtifactTargets(artifactFile,ROOT):undefined;}
catch(error){if(isCommandExit(error))throw error;throw traceFailure(error);}

// The replay: every recorded binary, or those of the owed targets.
const {replayed,missing}=narrowReplay(recorded,(r)=>artifactTargets?.get(r.argv[0])?.source,owedTargets);
if (missing.length) {
  console.log(`  NOT MEASURED: NTS_RUST_TARGETS names target(s) Cargo built no test binary for: ${missing.join(" ")}`);
  exitCommand(2);
}
if (owedTargets) console.log(`  Rust test targets: ${replayed.length} of ${recorded.length} test binaries, the ones NTS_RUST_TARGETS names`);
const name = (r) => artifactTargets?.get(r.argv[0])?.source ?? `${r.cwd.replace(`${ROOT}/`, "")} ${r.argv[0].split("/").pop()}`;
const keyed = new Map(replayed.map((r) => [name(r), r]));
const queue = longestFirst("tests", [...keyed.keys()], () => "/nonexistent");
const results = new Map();
const cost = {};
let next = 0;
let active=0,peakActive=0;
/** @type {string[]} */
const traceFailures=[];
/** @type {{path:string;sha256:string;bytes:number}[]} */
const executionReceipts=[];
/** @type {(key:string)=>Promise<void>} */
const runOne = (key) =>
  new Promise((done) => {
    const r = keyed.get(key);
    const target=artifactTargets?.get(r.argv[0]);
    if(artifactTargets&&!target)throw traceFailure('Cargo named no target for '+r.argv[0]);
    const began = Date.now();
    const scratch = new TestScratch(join(work, "scratch"), r.argv[0]);
    // Cargo's recorded environment can include rustup's selected toolchain.
    // The incoming caller environment owns the override check.
    const replayCargoGuard=cargoConfiguration([ROOT,r.cwd,scratch.path],process.env);
    const trace=traceDirectory?join(traceDirectory,'binary-'+recorded.indexOf(r)+'.raw.gz'):undefined;
    const replayEnvironment=scratch.environment(r.env);
    const instruments=join(work,'instruments',String(recorded.indexOf(r)));
    mkdirSync(instruments,{recursive:true});
    assignOwnedValues(replayEnvironment,{[RUST_TEST_INSTRUMENTS]:instruments});
    /** @type {ReturnType<typeof prepareRustTestExecution>|undefined} */
    let execution;
    try{execution=trace&&artifactFile?prepareRustTestExecution({artifacts:artifactFile,root:ROOT,cwd:r.cwd,argv:r.argv,env:replayEnvironment,
      roots:[workRoot.receipt,scratch.receipt],runStart:workRoot.startedAt}):undefined;}
    catch(error){
      if(isCommandExit(error))throw error;
      const failure=traceFailure(error);traceFailures.push(failure.message);
      const leftovers=scratch.finish();
      results.set(key,{status:2,signal:null,out:leftovers.join('\n'),traceProblems:[failure.message],replayMeasured:false,seconds:0});
      done();return;
    }
    const imageSession=trace&&imageReader&&fileObserver?observerImageSession(imageReader,fileObserver.receipt,trace.replace(/\.raw\.gz$/,'.image-reader.log'),replayEnvironment):undefined;
    const invocation=rustTestCommand(key,fileObserver?.executable??r.argv[0],
      trace?(imageSession?imageSession.arguments(trace,r.argv[0],r.argv.slice(1)):fileObserverArguments(trace,r.argv[0],r.argv.slice(1))):r.argv.slice(1),replayEnvironment);
    const child = spawn(invocation.command,invocation.args,{cwd:r.cwd,env:invocation.env,stdio:["ignore","pipe","pipe",...(imageSession?[imageSession.input,imageSession.output]:[])]});
    child.once('spawn',()=>{active++;peakActive=Math.max(peakActive,active);});
    if(!child.stdout||!child.stderr)throw traceFailure('replay output pipes unavailable');
    let out = "";
    child.stdout.on("data", (c) => (out += c));
    child.stderr.on("data", (c) => (out += c));
    child.on("error", (e) => { out += `error: ${e.message}\n`; });
    child.on("close", async (status, signal) => {
      if(child.pid!==undefined)active--;
      const traceProblems=[];
      let completedFailure=false;
      let replayMeasured=false;
      /** @type {ReturnType<typeof rustTestInstruments>} */
      let instrument;
      try{instrument=rustTestInstruments(instruments,status,out);}
      catch(error){
        if(isCommandExit(error))throw error;
        out+='error: read Rust test instrument reports: '+String(error)+'\n';
      }
      const instrumentOnly=instrument?.completedFailures===0;
      if(trace){
        let publishingIndex=false;
        try{
          await imageSession?.finish();
          publishingIndex=true;
          const complete=await publishInputTrace({raw:trace,output:trace.replace(/\.raw\.gz$/,'.index.jsonl.gz'),cwd:r.cwd,root:ROOT,target,observer:fileObserver?.receipt});
          publishingIndex=false;
          replayMeasured=true;
          completedFailure=!instrumentOnly&&(complete.terminal.exit!==0||complete.terminal.signal!==0);
          if(!execution)throw Error('missing pre-spawn replay receipt');
          const path=trace.replace(/\.raw\.gz$/,'.execution.json');
          durableRecord(path,execution.finish(complete.raw,complete.terminal.root));
          const bytes=readFileSync(path);executionReceipts.push({path,sha256:createHash('sha256').update(bytes).digest('hex'),bytes:bytes.length});
        }
        catch(error){
          if(isCommandExit(error))throw error;
          traceProblems.push(traceFailure(error).message);
          if(publishingIndex&&error instanceof Error&&'code' in error){
            // A write can stop index derivation before it sees the terminal.
            // Only a complete raw observation can supply the binary status.
            try{
              const {terminal}=await readFileObservation(trace,()=>{});
              replayMeasured=true;
              completedFailure=!instrumentOnly&&(terminal.exit!==0||terminal.signal!==0);
            }catch(rawError){if(isCommandExit(rawError))throw rawError;}
          }
          if(!replayMeasured)status=2;
        }
      }
      cost[key] = (Date.now() - began) / 1000;
      try{replayCargoGuard.verify();}catch(error){
        if(isCommandExit(error))throw error;
        const failure=error instanceof ToolingInstrumentError?error:new ToolingInstrumentError('tooling-setup',String(error),{cause:error});
        traceProblems.push(failure.message);replayMeasured=false;if(!completedFailure)status=2;
      }
      traceFailures.push(...traceProblems);
      const leftovers = scratch.finish();
      if (leftovers.length) out += `error: test scratch leaked by ${key} (removed):\n${leftovers.join(", ")}\n`;
      retainMeasurement(invocation,status===0&&!leftovers.length&&!traceProblems.length);
      results.set(key, { status: leftovers.length ? 1 : status, signal, out, traceProblems, completedFailure,
        replayMeasured, seconds: cost[key], instrumentOnly: instrumentOnly&&!leftovers.length, unmeasured: instrument?.cases??[] });
      done();
    });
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
for (const r of replayed) {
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
    completedRed ||= res.completedFailure || !res.traceProblems.length;
  }
}
completedRed ||= failed>0;
for (const r of replayed){
  const key=name(r),res=results.get(key);
  if(res.status!==0){
    console.log(`  ---- ${key}: ${res.error ?? (res.signal ? `killed by ${res.signal}` : `exit ${res.status}`)}`);
    /** @type {Set<string>} */
    const diagnosticCases=new Set();
    if(completedRed)for(const report of res.unmeasured??[])diagnosticCases.add(report.name);
    console.log(failureReport(res.out,diagnosticCases).join("\n"));
  }
  for(const problem of res.traceProblems){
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
console.log(`  ${replayed.length} test binaries, ${doctests} doctest crate(s): ${passed} passed, ${failed} failed, ${ignored} ignored` +
  (instrumentFailures.length?`, ${instrumentFailures.length} not measured`:"") +
  ` (build and doctests ${Math.round(compiled)} s, binaries ${Math.round((Date.now() - started) / 1000 - compiled)} s at ${JOBS} at once; slowest ${slowest})`);
publishMeasurements();
if(traceDirectory){
  try{durableRecord(join(traceDirectory,'executions.json'),{version:1,executions:executionReceipts.sort((a,b)=>a.path.localeCompare(b.path))});}
  catch(error){
    if(isCommandExit(error))throw error;
    if(!completedRed)throw error;
    console.error(replayDiagnostic('execution manifest unwritten: '+String(error)));
  }
}
recordCosts("tests",cost,completedRed?error=>console.error(replayDiagnostic('Rust test scheduling cache unwritten: '+String(error))):undefined);
if(traceDirectory&&bad.length&&[...results.values()].every(result=>result.replayMeasured)){
  // Replay results own binary statuses. Individual libtest cases appear
  // only in the output, while the key here is Cargo's target source path.
  try{writeFailedReplayTargets(traceDirectory,bad.map(({key})=>key));}
  catch(error){
    if(isCommandExit(error))throw error;
    const code=error&&typeof error==='object'&&'code' in error&&typeof error.code==='string'?error.code:'write failed';
    const reason='failed-replay receipt unwritten: '+code;
    console.error(replayDiagnostic(reason));
    try{publishStepInstrument('completed-regression',reason,process.env,bad.length);}
    catch(publication){
      if(isCommandExit(publication))throw publication;
      console.error(replayDiagnostic('failed-replay verdict receipt unwritten: '+String(publication)));
    }
  }
}
if (!bad.length && !instrumentFailures.length && !owedTargets) {
  const pruned = pruneTestArtifacts(recorded.map((r) => r.argv[0]));
  console.log(`  test cache: removed ${pruned.binaries} obsolete executable(s), ${(pruned.bytes / 2 ** 30).toFixed(2)} GiB; current run kept`);
}
// An instrument abort is not a product verdict. A real replay failure,
// including one from a different case in the same binary, still wins.
if(instrumentFailures.length&&!completedRed){
  publishToolingFailure(new ToolingInstrumentError('tooling-setup',[...instrumentFailures,...traceFailures].join('\n')));
  exitCommand(2);
}
// An incomplete census cannot judge the product, or erase a completed failed assertion.
if(traceFailures.length&&!completedRed)publishToolingFailure(new ToolingInstrumentError('tooling-setup',traceFailures.join('\n')));
if(nativeTail&&!traceFailures.length&&!bad.length){
  const native=rustTestCommand(RUST_TEST_NATIVE,'bash',[fileURLToPath(new URL('../conformance/c-tests.sh',import.meta.url))],process.env);
  const result=spawnSync(native.command,native.args,{cwd:ROOT,env:native.env,stdio:'inherit'});
  retainMeasurement(native,result.status===0);
  publishMeasurements();
  if(result.error)throw result.error;
  if(result.status!==0)exitAfterOutput(result.status??1);
}
exitAfterOutput(completedRed?1:traceFailures.length?2:bad.length === 0 ? 0 : 1);
