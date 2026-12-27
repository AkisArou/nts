import {cargoSync} from './cargo.ts';
import {gitArguments} from "./git-arguments/main.ts";
import {copyModuleClosure} from "./module-closure-fixture.ts";
import {testEnvironment} from "./test-environment.ts";
import {ENVIRONMENT_CONTEXT} from "../differential/oracle-seal/main.ts";
import assert from "node:assert/strict";
import {deriveInputTrace,readDoctestCalls,readFailedReplayTargets,type InputIndexEnd,type InputIndexObservation,type InputSubject,type InputTraceDerivation} from "./rust-test-inputs.ts";
import {traceCaptures} from './rust-input-coverage.ts';
import {validateRustInputCapture} from './rust-input-validation.ts';
import {readFileObservation,retainedFileObserverReceipt,type InputAttempt,type ObservationEnd,type ObservationRow} from './file-input-observer.ts';
import {framedFailureEvidence} from "./failure-identity.ts";
import {readRustTestObservations} from "./rust-test-measurement.ts";
import {completedStep,DIAGNOSTIC_ONLY_PREFIX,readStepInstrument} from "./step-result.ts";
import {fixtureInput} from "./reader-inputs/main.ts";
import {spawnTest,waitFor} from "./test-wait.ts";
import { spawn, spawnSync, type ChildProcess, type SpawnSyncReturns } from "node:child_process";
import {liveProcessStat,readProcessStat,unreadableIsAbsent} from "../differential/process-stat/main.ts";
import { appendFileSync, closeSync, copyFileSync, existsSync, openSync, linkSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir, userInfo } from "node:os";
import { createRequire } from 'node:module';
import { dirname, join } from "node:path";
import { test } from "node:test";
import { gunzipSync, gzipSync } from "node:zlib";
import { pruneTestArtifacts } from "./test-artifacts.ts";

const tracedReplay=fixtureInput(new URL("./rust-inputs.ts",import.meta.url),{dataNamespaces:{}});

function assertFixtureToolchain(root:string):void {
  const channel=/^channel\s*=\s*"([^"]+)"/m.exec(readFileSync(new URL('../../rust-toolchain.toml',import.meta.url),'utf8'))![1]!;
  const info=JSON.parse(readFileSync(join(root,'target/.rustc_info.json'),'utf8')) as {outputs:Record<string,{success?:boolean;stdout?:string}>};
  const versions=Object.values(info.outputs).filter(row=>row.success&&row.stdout?.startsWith('rustc ')).map(row=>/^rustc (\d+\.\d+\.\d+)\b/.exec(row.stdout!)?.[1]);
  assert.equal(versions.length,1,'the fixture build recorded its compiler version');
  const version=versions[0];assert.ok(version);
  assert.equal(version.split('.').slice(0,channel.split('.').length).join('.'),channel,'the fixture build ran the pinned compiler');
  process.stdout.write('fixture build rustc: '+version+'\n');
}

/** Stage the parsed module graph, then give the tree its own Git inventory. */
function testsFixture(root: string): void {
  copyModuleClosure([tracedReplay], root);
  // The traced observer's image reader uses the installed TypeScript parser.
  // Package acquisition is separate from executable-module staging.
  mkdirSync(join(root,'node_modules'));
  symlinkSync(dirname(createRequire(import.meta.url).resolve('typescript/package.json')),join(root,'node_modules/typescript'));
  const initialized = spawnSync("git", gitArguments(["init", "--quiet"]), {cwd: root, encoding: "utf8",
    env: {...testEnvironment(), GIT_DIR: join(root,".git"), GIT_WORK_TREE: root,
      GIT_CONFIG_GLOBAL: "/dev/null", GIT_CONFIG_NOSYSTEM: "1"}});
  assert.equal(initialized.status, 0, initialized.stderr);
}

function testsHelper(root: string, destination: string, owned: NodeJS.ProcessEnv, route:"tests"|"rust-inputs", nativeTail: boolean): {args:string[];env:NodeJS.ProcessEnv} {
  const env=testEnvironment({
    // This workspace exercises Cargo replay and never invokes the compiler.
    NTS_BIN: join(root, "unused-nts"),
    CARGO_TARGET_DIR: join(root, "target"), CARGO_BUILD_JOBS: "1",
    CARGO_INCREMENTAL: undefined, NTS_TEST_PROFILE: undefined, NTS_TESTS_JOBS: "1",
    NTS_GATE_COSTS_DIR: join(root, "costs"), NTS_RUST_INPUT_TRACE: destination, ...owned,
  });
  if(route==="rust-inputs"){
    const temporary=join(destination,"tmp");
    const prior=env[ENVIRONMENT_CONTEXT];
    const context=prior?JSON.parse(prior):{report:{version:1,host:{},ambient:{}},owned:{}};
    env[ENVIRONMENT_CONTEXT]=JSON.stringify({...context,temporary:{...context.temporary,path:temporary}});
    env.NTS_GATE_RUN_DIR=destination;
    env.NTS_GATE_STEP_DISK=JSON.stringify({path:join(temporary,route),id:"receipt-fault"});
  }
  return {args:[join(root, "tooling/gate",route==="tests"?"tests.mjs":"rust-inputs.ts"),...(nativeTail?["--native-tail"]:[])],env};
}
function runTestsHelper(root: string, destination: string, owned: NodeJS.ProcessEnv = {}, route:"tests"|"rust-inputs"="tests", nativeTail=false): SpawnSyncReturns<string> {
  const {args,env}=testsHelper(root,destination,owned,route,nativeTail);
  return spawnSync(process.execPath, args, {cwd: root, encoding: "utf8", env});
}
/** runTestsHelper's run, started: the test acts while it runs. */
/** The helper's run: `ended` once its output has closed, which a process it
 * left running delays; `exited` and `output` without waiting for that. */
function startTestsHelper(root: string, destination: string, owned: NodeJS.ProcessEnv, route:"tests"|"rust-inputs"): {child:ChildProcess;
  ended:Promise<{status:number|null;signal:NodeJS.Signals|null;stdout:string;stderr:string}>;exited:()=>boolean;closed:()=>boolean;output:()=>string} {
  const {args,env}=testsHelper(root,destination,owned,route,false);
  const child=spawn(process.execPath, args, {cwd: root, env, stdio: ["ignore","pipe","pipe"]});
  let stdout="",stderr="",closed=false;
  child.stdout.on("data",chunk=>{stdout+=chunk;});child.stderr.on("data",chunk=>{stderr+=chunk;});
  const ended=new Promise<{status:number|null;signal:NodeJS.Signals|null;stdout:string;stderr:string}>((resolve,reject)=>{
    child.once("error",reject);child.once("close",(status,signal)=>{closed=true;resolve({status,signal,stdout,stderr});});});
  return {child,ended,exited:()=>child.exitCode!==null||child.signalCode!==null,closed:()=>closed,output:()=>stdout+stderr};
}

function assertHelperOutcome(result: SpawnSyncReturns<string>, arm: string, status: number | "nonzero", outcome: RegExp): string {
  const spawnError = result.error as NodeJS.ErrnoException | undefined;
  const diagnostic = [
    `tests.mjs (${arm}) exited with status ${result.status ?? "<none>"}`,
    `signal ${result.signal ?? "<none>"}`,
    `spawn error ${spawnError ?? "<none>"}${spawnError?.code === "ENOBUFS" ? " (output truncated by spawn buffer limit)" : ""}`,
    "-- stdout --", result.stdout ?? "",
    "-- stderr --", result.stderr ?? "",
  ].join("\n");
  assert.ok(!result.error && result.signal === null && result.status !== null, diagnostic);
  if (status === "nonzero") assert.notEqual(result.status, 0, diagnostic);
  else assert.equal(result.status, status, diagnostic);
  assert.match(result.stdout, outcome, diagnostic);
  return diagnostic;
}

function assertFailedReplay(result: SpawnSyncReturns<string>): string {
  return assertHelperOutcome(result, "failed product replay", "nonzero", /2 passed, 1 failed/);
}

test("the gate tests helper names a spawn failure before checking its outcome", () => {
  const root = mkdtempSync(join(tmpdir(), "nts-test-helper-launch-"));
  try {
    const result = spawnSync(process.execPath, ["--version"], {
      cwd: join(root, "missing"),
      encoding: "utf8",
    });
    assert.throws(() => assertFailedReplay(result), (error: unknown) => {
      assert.ok(error instanceof assert.AssertionError);
      assert.match(error.message, /exited with status <none>/);
      assert.match(error.message, /spawn error .*ENOENT/);
      return true;
    });
  } finally { rmSync(root, { recursive: true, force: true }); }
});

test("the file input observer distinguishes an incomplete drain from unreadable attempt facts", async () => {
  const root=mkdtempSync(join(tmpdir(),'nts-test-fact-verdict-'));
  try {
    const empty={hex:'',error:0,truncated:false,null:false};
    const attempt:InputAttempt={kind:'attempt',id:'1',tid:1,tgid:1,ppid:0,birth:'1',parentBirth:'0',
      syscall:'openat',operation:'open',outcome:'unknown',canceled:true,factsComplete:false,args:['0','0','0','0','0','0'],
      cwd:{...empty,error:2},image:empty,argvRead:false,argv:empty,paths:[],dirfds:[]};
    const rows:ObservationRow[]=[{kind:'start',version:2,mechanism:'seccomp-user-notification',noNewPrivileges:true},
      {kind:'root-start',root:1},attempt,{kind:'root-exit',root:1,exit:0,signal:0}];
    const end:ObservationEnd={kind:'complete',complete:false,root:1,entered:true,execErrno:0,exit:0,signal:0,
      attempts:1,errors:1,drainComplete:true,observerSignal:0};
    for(const [drainComplete,message] of [
      [true,'file input observer: unreadable or truncated attempt facts'],
      [false,'file input observer: incomplete census (attempts 1/1, errors 1)'],
    ] as const){
      const file=join(root,`drain-${drainComplete}.gz`);
      writeFileSync(file,gzipSync([...rows,{...end,drainComplete}].map(row=>JSON.stringify(row)+'\n').join('')));
      const visited:ObservationRow['kind'][]=[];
      await assert.rejects(readFileObservation(file,row=>{visited.push(row.kind);}),{message});
      assert.deepEqual(visited,['start','root-start']);
    }
  } finally { rmSync(root,{recursive:true,force:true}); }
});

function retainRawCaptures(root:string,scratch:string):string|undefined {
  const captures=readdirSync(root,{withFileTypes:true}).filter(entry=>entry.isDirectory()).flatMap(entry=>
    readdirSync(join(root,entry.name),{withFileTypes:true})
      .filter(file=>file.isFile()&&/\.raw\.gz(?:\.pending\.[1-9]\d*)?$/.test(file.name))
      .map(file=>({directory:entry.name,name:file.name})));
  if(!captures.length)return;
  mkdirSync(scratch,{recursive:true});
  const kept=mkdtempSync(join(scratch,'failed-rust-input-'));
  for(const {directory,name} of captures)copyFileSync(join(root,directory,name),join(kept,directory+'-'+name));
  return kept;
}

test('raw capture retention preserves unpublished Cargo and replay artifacts',()=>{
  const root=mkdtempSync(join(tmpdir(),'nts-retain-raw-trace-'));
  try{
    const traces=join(root,'traces'),cargo=join(traces,'cargo'),replay=join(traces,'replay'),scratch=join(root,'scratch');
    mkdirSync(cargo,{recursive:true});mkdirSync(replay);
    assert.equal(retainRawCaptures(traces,scratch),undefined);
    writeFileSync(join(cargo,'cargo.raw.gz.pending.41'),'unpublished Cargo bytes');
    writeFileSync(join(replay,'binary-0.raw.gz.pending.42'),'unpublished replay bytes');
    writeFileSync(join(replay,'binary-1.raw.gz'),'published replay bytes');
    const kept=retainRawCaptures(traces,scratch);
    assert.ok(kept);
    assert.deepEqual(readdirSync(kept).sort(),[
      'cargo-cargo.raw.gz.pending.41','replay-binary-0.raw.gz.pending.42','replay-binary-1.raw.gz',
    ]);
    assert.equal(readFileSync(join(kept,'cargo-cargo.raw.gz.pending.41'),'utf8'),'unpublished Cargo bytes');
    assert.equal(readFileSync(join(kept,'replay-binary-0.raw.gz.pending.42'),'utf8'),'unpublished replay bytes');
  }finally{rmSync(root,{recursive:true,force:true});}
});

test("the gate tests helper replays Cargo's environment from incremental nts-dev artifacts", async t => {
  const root = mkdtempSync(join(tmpdir(), "nts-test-build-env-"));
  try {
    testsFixture(root);
    mkdirSync(join(root, "src"));
    const profile=readFileSync(new URL("../../Cargo.toml",import.meta.url),"utf8").split(/(?=^\[)/m).find(part=>part.startsWith("[profile.nts-dev]"))!;
    writeFileSync(join(root, "Cargo.toml"), '[package]\nname="gate-build-env"\nversion="0.0.0"\nedition="2024"\n'+profile);
    writeFileSync(join(root, "build.rs"), 'fn main() { println!("cargo:rustc-env=ACTUAL_OPT_LEVEL={}", std::env::var("OPT_LEVEL").unwrap()); }\n');
    writeFileSync(join(root, "src/lib.rs"), `#[test] fn optimized_build() {
      assert_eq!(env!("ACTUAL_OPT_LEVEL"), "3");
      assert_eq!(std::env::var("CARGO_INCREMENTAL").unwrap(), "1");
      assert_eq!(std::env::var("NTS_CHECKERS").unwrap(), "1");
      assert!(cfg!(debug_assertions));
    }\n`);
    mkdirSync(join(root,'runtime-data'));writeFileSync(join(root,'runtime-data/value'),'runtime');
    appendFileSync(join(root,'src/lib.rs'),'\n/// ```\n/// std::env::set_current_dir("runtime-data").unwrap();\n/// assert_eq!(std::fs::read_to_string("value").unwrap(), "runtime");\n/// ```\npub fn doc_input() {}\n#[test] fn runtime_input() {\nassert_eq!(std::fs::read_to_string("runtime-data/value").unwrap(), "runtime");\nassert!(std::fs::read_to_string("runtime-data/missing").is_err());\nassert_eq!(std::fs::read_dir("runtime-data").unwrap().count(), 1);\n}\n');
    const trace=join(root,'input-trace');
    const result = runTestsHelper(root, trace);
    assertHelperOutcome(result, "successful replay", 0, /1 test binaries, 1 doctest crate\(s\): 2 passed, 0 failed/);
    assert.throws(()=>readFailedReplayTargets(trace),{code:'ENOENT'});
    assertFixtureToolchain(root);
    // The traced run writes each raw capture and its receipts, nothing derived.
    assert.deepEqual(readdirSync(trace).filter(name=>name.includes('.index.')),[]);
    const derived=async(capture:InputTraceDerivation)=>{
      const observations:InputIndexObservation[]=[];let complete:InputIndexEnd|undefined;
      await deriveInputTrace(capture,row=>{if(row.kind==='observation')observations.push(row);if(row.kind==='index-complete')complete=row;});
      return {observations,complete};
    };
    const retainedCalls=readDoctestCalls(join(trace,'doctest-calls'));
    assert.equal(retainedCalls.length,1,'the actual executable doctest call survives command scratch cleanup');
    const observerReceipt=retainedFileObserverReceipt(JSON.parse(readFileSync(join(trace,'observer-receipt.json'),'utf8')));
    const cargo=await derived({root,cwd:root,raw:join(trace,'cargo.raw.gz'),observer:observerReceipt,doctestCalls:retainedCalls});
    assert.equal(cargo.complete?.terminal.complete,true);
    const replayed=traceCaptures(root,trace).find(capture=>capture.file==='binary-0.raw.gz');
    assert.ok(replayed?.execution&&replayed.capture.observer);assert.equal(replayed.capture.target?.source,'src/lib.rs');
    const binary=await derived({...replayed.capture,observer:replayed.capture.observer});
    // The replay receipt binds its raw capture by path, bytes and digest: the
    // validator derives from the raw it is given and holds it to the receipt.
    const targets=new Map([['src/lib.rs',{target:{...replayed.capture.target,unitTests:true,doctests:true},
      snapshot:{files:[],ownedFiles:[],moduleFiles:[],hostFiles:[],placingFiles:[],stagingFiles:[],directories:[],optionalFiles:[],memberships:[],projectMatches:[],observations:[]}}]]);
    const validate=(raw:string,output:string)=>validateRustInputCapture({capture:{...replayed.capture,raw},execution:replayed.execution!,targets,output:join(root,output)});
    await validate(replayed.capture.raw,'bound.validation.gz');
    const alias=join(root,'aliased.raw.gz');copyFileSync(replayed.capture.raw,alias);
    await assert.rejects(validate(alias,'aliased.validation.gz'),/replay receipt differs from its raw capture/);
    const changed=join(root,'changed.raw.gz');writeFileSync(changed,gzipSync(gunzipSync(readFileSync(replayed.capture.raw)),{level:1}));
    copyFileSync(replayed.capture.raw,join(root,'bound.raw.gz'));copyFileSync(changed,replayed.capture.raw);
    await assert.rejects(validate(replayed.capture.raw,'changed.validation.gz'),/replay receipt differs from its raw capture/);
    copyFileSync(join(root,'bound.raw.gz'),replayed.capture.raw);
    const named=(subject:InputSubject)=>subject.kind==='descriptor'?subject.target:subject.anchor.kind==='absolute'?subject.name:subject.anchor.path+'/'+subject.name;
    assert.ok(cargo.observations.some(row=>row.phase==='doctest-runtime'&&row.source==='src/lib.rs'&&row.cwd===join(root,'runtime-data')&&row.subjects.some(subject=>subject.kind==='path'&&subject.name==='value'&&named(subject)===join(root,'runtime-data/value'))));
    assert.ok(cargo.observations.some((row:{phase:string})=>row.phase==='rustdoc-setup'));
    assert.ok(binary.observations.some(row=>row.subjects.some(subject=>named(subject)===join(root,'runtime-data/missing'))&&row.outcome==='unknown'));
    assert.ok(binary.observations.some(row=>row.subjects.some(subject=>named(subject)===join(root,'runtime-data'))&&row.operation==='directory'));
    assert.ok(existsSync(join(root,"target/nts-dev/incremental")));
    assert.equal(existsSync(join(root,"target/debug")),false);
    // An instrument abort makes its case unmeasured. Its diagnostics and
    // libtest status cannot create a replay failure or erase a real one.
    const lib=join(root,"src/lib.rs"),cleanLib=readFileSync(lib,"utf8");
    const guardReceipt=join(root,"guard-step-result.json");
    const guardStep={NTS_GATE_STEP:"rust-inputs",NTS_GATE_STEP_ATTEMPT:"guard-receipt",NTS_GATE_STEP_RESULT:guardReceipt};
    appendFileSync(lib,`
#[test] fn observer_stall() {
    let reports = std::path::PathBuf::from(std::env::var_os("NTS_RUST_TEST_INSTRUMENTS").unwrap());
    std::fs::write(reports.join("observer_stall"), "file observer stalled").unwrap();
    panic!("NOT MEASURED: file observer stalled\\nNo space left on device in observer output");
}
`);
    const guardTrace=join(root,"guard-only-trace");
    const guardOnly=runTestsHelper(root,guardTrace,guardStep);
    assertHelperOutcome(guardOnly,"instrument-only guard",2,/2 passed, 0 failed, 0 ignored, 1 not measured/);
    const guardResult=readStepInstrument(guardReceipt,guardStep.NTS_GATE_STEP,guardStep.NTS_GATE_STEP_ATTEMPT);
    assert.ok(guardResult);
    assert.equal(guardResult.verdict,"INSTRUMENT");
    assert.match(guardResult.reason,/observer_stall: file observer stalled/);
    assert.throws(()=>readFailedReplayTargets(guardTrace),{code:"ENOENT"});
    rmSync(guardReceipt);
    appendFileSync(lib,'\n#[test] fn guard_product_failure() { panic!("guard product failure"); }\n');
    const guardMixedTrace=join(root,"guard-mixed-trace");
    const guardMixed=runTestsHelper(root,guardMixedTrace,guardStep);
    assertHelperOutcome(guardMixed,"guard and completed assertion",1,/2 passed, 1 failed, 0 ignored, 1 not measured/);
    assert.match(guardMixed.stdout,/guard product failure/);
    assert.equal(readStepInstrument(guardReceipt,guardStep.NTS_GATE_STEP,guardStep.NTS_GATE_STEP_ATTEMPT),undefined);
    assert.equal(completedStep(guardMixed.status,guardMixed.signal,guardMixed.stdout+guardMixed.stderr).verdict,"FAIL");
    assert.deepEqual(readFailedReplayTargets(guardMixedTrace),["src/lib.rs"]);
    writeFileSync(lib,cleanLib);

    // Mutate only the private staged observer: successful product tests with
    // incomplete observations must keep their named instrument diagnostic.
    const observer=join(root,'tooling/gate/file-input-observer.c'),before=readFileSync(observer,'utf8');
    const completion='bool complete = drained && !errors && !output_failed;';
    const broken=before.replace(completion,'if (strstr(argv[command_index], "/deps/")) drained = false;\n  '+completion);
    assert.notEqual(broken,before);writeFileSync(observer,broken);
    const stepResult=join(root,'step-result.json');
    const step = {NTS_GATE_STEP:'tests',NTS_GATE_STEP_ATTEMPT:'trace-control',NTS_GATE_STEP_RESULT:stepResult};
    const unmeasured = runTestsHelper(root, join(root, "broken-trace"), step);
    assertHelperOutcome(unmeasured, "incomplete replay census", 2, /NOT MEASURED: Rust test inputs: Error: file input observer: incomplete census/);
    const instrument=readStepInstrument(stepResult,'tests','trace-control');
    assert.ok(instrument);assert.equal(instrument.verdict,'INSTRUMENT');assert.equal(instrument.kind,'tooling-setup');
    assert.match(instrument.reason,/file input observer: incomplete census/);
    // A completed product failure remains a failure even with the same broken census.
    rmSync(stepResult);appendFileSync(join(root,'src/lib.rs'),'\n#[test] fn real_failure() { panic!("product-control"); }\n');
    const product = runTestsHelper(root, join(root, "failed-product-trace"), step);
    const productDiagnostic=assertFailedReplay(product);
    assert.match(product.stdout,/NOT MEASURED: Rust test inputs: Error: file input observer: incomplete census/,productDiagnostic);
    assert.equal(existsSync(stepResult),false);
    writeFileSync(observer,before);
    const completeRed=join(root,"complete-failed-replay");
    assertFailedReplay(runTestsHelper(root,completeRed,step));
    assert.deepEqual(readFailedReplayTargets(completeRed),["src/lib.rs"]);
    // Fail only the identity publication. The reporter still gets the traced
    // replay's diagnostics and its typed verdict on the inherited step path.
    const writer=join(root,"tooling/gate/durable-record.ts"),source=readFileSync(writer,"utf8");
    const writeSite="writeFileSync(record.file!,bytes);publish(record);";
    const streamSite="const record=publication(path),input=new PassThrough();";
    assert.equal(source.split(writeSite).length,2,"intercept the durable write once");
    assert.equal(source.split(streamSite).length,2,"intercept the streaming write once");
    const fault=`
      if(process.env.REPLAY_WRITE_FAULT&&path.endsWith(process.env.REPLAY_WRITE_FAULT)){
        throw Object.assign(new Error("No space left on device writing "+path),{code:"ENOSPC"});
      }
    `;
    writeFileSync(writer,"let observationWrites=0;\n"+source.replace(writeSite,`
      if(path.endsWith("/rust-test-units.json")&&++observationWrites===Number(process.env.TEST_OBSERVATION_WRITE_FAULT)){
        throw Object.assign(new Error("No space left on device writing rust-test-units.json"),{code:"ENOSPC"});
      }
      ${fault}
      ${writeSite}
    `).replace(streamSite,fault+streamSite));
    const costs=join(root,"tooling/gate/costs.mjs"),costSource=readFileSync(costs,"utf8");
    const costWrite='writeFileSync(join(DIR, `${tool}.json`), JSON.stringify(merged, null, 1) + "\\n");';
    assert.equal(costSource.split(costWrite).length,2,"intercept the scheduling cache write once");
    writeFileSync(costs,costSource.replace(costWrite,`
      if(tool==="tests"&&process.env.TEST_COST_WRITE_FAULT){
        throw Object.assign(new Error("No space left on device writing tests.json"),{code:"ENOSPC"});
      }
      ${costWrite}
    `));
    const reportResult=join(root,"reporter-step-result.json");
    const reportStep={NTS_GATE_STEP:"rust-inputs",NTS_GATE_STEP_ATTEMPT:"failed-replay-receipt",NTS_GATE_STEP_RESULT:reportResult};
    const reporter=runTestsHelper(root,join(root,"reporter-run"),{...reportStep,REPLAY_WRITE_FAULT:"/failed-replay-targets.json"},"rust-inputs");
    const combined=reporter.stdout+reporter.stderr;
    const observed=readStepInstrument(reportResult,reportStep.NTS_GATE_STEP,reportStep.NTS_GATE_STEP_ATTEMPT);
    assert.equal(observed?.verdict,"FAIL",combined);
    assert.ok(observed);
    assert.equal(observed.kind,"completed-regression");
    assert.equal(observed.completedFailures,1);
    assertHelperOutcome(reporter,"failed receipt after completed replay",1,/2 passed, 1 failed/);
    assert.match(reporter.stdout,/---- src\/lib\.rs: exit 101/);
    assert.match(reporter.stdout,/test real_failure \.\.\. FAILED/);
    assert.ok(reporter.stderr.split("\n").includes(DIAGNOSTIC_ONLY_PREFIX+"failed-replay receipt unwritten: ENOSPC"));
    assert.match(reporter.stderr,/rust-inputs: no failed replay target identity: .*ENOENT/);
    assert.doesNotMatch(combined,/^nts failure identity /m);
    const instrumentWriter=join(root,"tooling/differential/command-entry/instrument.ts");
    const instrumentSource=readFileSync(instrumentWriter,"utf8");
    const instrumentSite="writeFileSync(temporary,JSON.stringify(result)+'\\n');";
    assert.equal(instrumentSource.split(instrumentSite).length,2,"intercept the completed replay's fallback verdict write once");
    writeFileSync(instrumentWriter,instrumentSource.replace(instrumentSite,`
      if(process.env.REPLAY_FALLBACK_WRITE_FAULT){
        throw Object.assign(new Error("No space left on device writing fallback verdict"),{code:"ENOSPC"});
      }
      ${instrumentSite}
    `));
    rmSync(reportResult);
    const noReceipt=runTestsHelper(root,join(root,"both-replay-receipts-unwritten"),{
      ...reportStep,REPLAY_WRITE_FAULT:"/failed-replay-targets.json",REPLAY_FALLBACK_WRITE_FAULT:"1",
    },"rust-inputs");
    const noReceiptOutput=noReceipt.stdout+noReceipt.stderr;
    assertHelperOutcome(noReceipt,"both replay receipts unwritten",1,/2 passed, 1 failed/);
    assert.match(noReceipt.stderr,/\[nts-diagnostic\] failed-replay verdict receipt unwritten: .*No space left on device/);
    assert.match(noReceipt.stderr,/rust-inputs: no failed replay target identity/);
    assert.doesNotMatch(noReceiptOutput,/^nts failure identity /m);
    assert.equal(readStepInstrument(reportResult,reportStep.NTS_GATE_STEP,reportStep.NTS_GATE_STEP_ATTEMPT),undefined);
    assert.equal(completedStep(noReceipt.status,noReceipt.signal,noReceiptOutput).verdict,"FAIL");
    writeFileSync(instrumentWriter,instrumentSource);
    // Both the aggregate trace manifest and the scheduling cache may fail
    // after a complete replay. The target is still measured, the paths aren't.
    const aggregate=runTestsHelper(root,join(root,"aggregate-fault"),{
      ...reportStep,REPLAY_WRITE_FAULT:"/executions.json",TEST_COST_WRITE_FAULT:"1",
    },"rust-inputs");
    assertHelperOutcome(aggregate,"failed aggregate after completed replay",1,/2 passed, 1 failed/);
    assert.match(aggregate.stderr,/execution manifest unwritten: .*No space left on device/);
    assert.match(aggregate.stderr,/Rust test scheduling cache unwritten: .*No space left on device/);
    assert.deepEqual(framedFailureEvidence("rust-inputs",aggregate.stdout),{rows:['["target","src/lib.rs"]'],unmeasuredKinds:["path"]});
    const aggregateInstrument=readStepInstrument(reportResult,reportStep.NTS_GATE_STEP,reportStep.NTS_GATE_STEP_ATTEMPT);
    assert.equal(aggregateInstrument?.verdict,"FAIL",aggregate.stderr);
    assert.equal(aggregateInstrument?.completedFailures,1);
    for(const suffix of [".execution.json"]){
      rmSync(reportResult);
      const partial=runTestsHelper(root,join(root,"binary-fault"+suffix),{
        ...reportStep,REPLAY_WRITE_FAULT:"/binary-0"+suffix,
      },"rust-inputs");
      assertHelperOutcome(partial,"failed per-binary output "+suffix,1,/2 passed, 1 failed/);
      assert.match(partial.stdout,/test real_failure \.\.\. FAILED/);
      assert.ok(partial.stdout.split("\n").some(line=>line.startsWith(DIAGNOSTIC_ONLY_PREFIX)&&line.includes("No space left on device writing")&&line.endsWith(suffix)),partial.stdout);
      assert.deepEqual(framedFailureEvidence("rust-inputs",partial.stdout),{rows:['["target","src/lib.rs"]'],unmeasuredKinds:["path"]});
      const partialInstrument=readStepInstrument(reportResult,reportStep.NTS_GATE_STEP,reportStep.NTS_GATE_STEP_ATTEMPT);
      assert.equal(partialInstrument?.verdict,"FAIL",partial.stderr);
      assert.equal(completedStep(partial.status,partial.signal,partial.stdout+partial.stderr,partialInstrument).verdict,"FAIL");
    }
    // A green replay whose prepared receipt cannot be written: the step's
    // disk is full, which its owner retries, never a held setup failure.
    {
      const red=readFileSync(lib,"utf8");writeFileSync(lib,cleanLib);rmSync(reportResult,{force:true});
      const prepared=runTestsHelper(root,join(root,"prepared-fault"),{...reportStep,REPLAY_WRITE_FAULT:"/binary-0.prepared.json"},"rust-inputs");
      const preparedInstrument=readStepInstrument(reportResult,reportStep.NTS_GATE_STEP,reportStep.NTS_GATE_STEP_ATTEMPT);
      assert.equal(preparedInstrument?.kind,"disk-full",prepared.stdout+prepared.stderr);
      assert.equal(preparedInstrument?.verdict,"INSTRUMENT");
      assert.match(preparedInstrument?.reason??"",/No space left on device writing .*\/binary-0\.prepared\.json/);
      writeFileSync(lib,red);rmSync(reportResult,{force:true});
    }
    // The tests route can also record per-unit scheduling observations.
    // Keep its publisher, while the private fixture owns the subprocesses.
    const measurement=join(root,"tooling/gate/rust-test-measurement.ts"),measurementSource=readFileSync(measurement,"utf8");
    const placement="const step=enabled?toolingSlice():undefined;";
    assert.equal(measurementSource.split(placement).length,2,"replace the fixture's measurement slice placement once");
    writeFileSync(measurement,measurementSource.replace(placement,"const step=undefined;"));
    for(const failedWrite of [1,2]){
      const observationRun=join(root,`observation-write-${failedWrite}-fault`);
      const observations=runTestsHelper(root,observationRun,{
        ...step,NTS_GATE_RUN_DIR:observationRun,TEST_OBSERVATION_WRITE_FAULT:String(failedWrite),
      },"tests",true);
      const diagnostic=assertHelperOutcome(observations,`failed timing observation write ${failedWrite}`,1,/2 passed, 1 failed/);
      assert.equal(readStepInstrument(stepResult,step.NTS_GATE_STEP,step.NTS_GATE_STEP_ATTEMPT),undefined);
      const verdict=completedStep(observations.status,observations.signal,observations.stdout+observations.stderr);
      assert.equal(verdict.verdict,"FAIL",`${verdict.instrument?.kind??verdict.reason}\n${diagnostic}`);
      assert.equal(observations.stderr.match(/Rust test scheduling history unwritten: .*No space left on device/g)?.length,1);
      assert.match(observations.stderr,/^\[nts-diagnostic\] Rust test scheduling history unwritten: .*No space left on device/m);
      const retained=readRustTestObservations(observationRun);
      assert.ok(retained,"the other scheduling observation was published");
      assert.deepEqual(retained.width,failedWrite===1?{planned:1,achieved:1}:undefined);
      assert.deepEqual(readFailedReplayTargets(observationRun),["src/lib.rs"]);
    }
    writeFileSync(measurement,measurementSource);
    writeFileSync(writer,source);
    writeFileSync(costs,costSource);
    // The step validates a replayed binary's capture while that replay still
    // runs: tests.mjs announces each capture as its binary starts. The live
    // test below runs until the fixture releases it, which it does only once
    // a coverage worker holds that binary's capture as followed. Without the
    // announcement, no capture is ever followed: each is validated once the
    // tests end. After a red replay, the step hands what it read and validated
    // to its reporter, which reads and validates nothing again. A signal to
    // the step while a replay runs reaches that replay, and the step ends
    // only once it has. The staged worker marks each capture it is handed,
    // with its process; the staged declarations name the fixture's one
    // target, with no inputs, and mark each process that reads them.
    {
      const red=readFileSync(lib,"utf8"),overlap=join(root,"overlap");
      const liveTest='\n#[test] fn live_replay() {\n    let overlap = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/overlap"));\n    if !overlap.exists() { return; }\n    std::fs::write(overlap.join("live"), "").unwrap();\n    while !overlap.join("release").exists() { std::thread::yield_now(); }\n}\n'.replace('std::fs::write(overlap.join("live"), "")','std::fs::write(overlap.join("live"), std::process::id().to_string())');
      const worker=join(root,"tooling/gate/rust-input-coverage-worker.ts"),workerSource=readFileSync(worker,"utf8");
      const handed="  reply({started:job.file});";
      assert.equal(workerSource.split(handed).length,2,"mark the capture a worker is handed once");
      writeFileSync(worker,"import {existsSync as overlapExists,writeFileSync as overlapMark} from 'node:fs';\n"+workerSource.replace(handed,
        "  if(overlapExists(job.capture.root+'/overlap'))overlapMark(job.capture.root+'/overlap/'+job.file+(job.follow?'.followed.':'.complete.')+process.pid,'');\n"+handed));
      const declarations=join(root,"tooling/gate/rust-input-declarations.ts"),declarationsSource=readFileSync(declarations,"utf8");
      writeFileSync(declarations,"import {existsSync,writeFileSync} from 'node:fs';\n"
        +"export function declaredRustInputs(root){if(existsSync(root+'/overlap'))writeFileSync(root+'/overlap/declarations.'+process.pid,'');"
        +"return new Map(JSON.parse(process.env.OVERLAP_DECLARATIONS));}\n");
      const tests=join(root,"tooling/gate/tests.mjs"),testsSource=readFileSync(tests,"utf8");
      const announcement="announce?.({kind:'capture-open',file,prepared})";
      assert.equal(testsSource.split(announcement).length,2,"one announcement of a capture as its binary starts");
      const owned={
        // Room for a capture beside the tests: a bound the forecast cannot reach.
        NTS_GATE_STEP_MEMORY_BYTES:String(2**50),
        OVERLAP_DECLARATIONS:JSON.stringify([...targets]),
      };
      const followed=(file:string)=>/^binary-\d+\.raw\.gz\.followed\.\d+$/.test(file);
      const validatedMark=(file:string)=>/\.raw\.gz\.(followed|complete)\.\d+$/.test(file);
      const read=(file:string)=>/^declarations\.\d+$/.test(file);
      const liveReplay=()=>{const text=existsSync(join(overlap,"live"))?readFileSync(join(overlap,"live"),"utf8"):"";return text?Number(text):undefined;};
      const alive=(pid:number)=>readProcessStat(pid,liveProcessStat,unreadableIsAbsent)?.live===true;
      const arm=async(name:string,source:string,announced:boolean)=>{
        rmSync(overlap,{recursive:true,force:true});mkdirSync(overlap);
        writeFileSync(lib,source+liveTest);
        writeFileSync(tests,announced?testsSource:testsSource.replace(announcement,"void 0"));
        const run=startTestsHelper(root,join(root,name),owned,"rust-inputs").ended;
        const release=()=>writeFileSync(join(overlap,"release"),"");
        let live:string[];
        try{
          await waitFor(name+": the live replay running",()=>liveReplay()!==undefined,{timeoutMs:300_000});
          if(announced)await waitFor(name+": a coverage worker following the live replay's capture",()=>readdirSync(overlap).some(followed),{timeoutMs:120_000});
          live=readdirSync(overlap).filter(followed);
        }catch(error){
          // A failed wait still ends the live replay, so the run it belongs to ends with the test.
          release();await run;throw error;
        }
        release();
        const result=await run;
        assert.equal(result.signal,null,result.stdout+result.stderr);
        const marks=readdirSync(overlap).filter(validatedMark).sort(),reads=readdirSync(overlap).filter(read);
        return {live,marks,reads,status:result.status,output:result.stdout+result.stderr};
      };
      const announced=await arm("overlap-announced",cleanLib,true);
      assert.equal(announced.live.length,1,"the live replay's capture was followed while it ran\n"+announced.output);
      const silent=await arm("overlap-unannounced",cleanLib,false);
      assert.deepEqual(silent.live,[],silent.output);
      assert.equal(silent.marks.filter(followed).length,0,"no capture followed without its announcement\n"+silent.output);
      assert.ok(silent.marks.some(file=>file.startsWith("binary-0.raw.gz.complete.")),"validated once the tests ended\n"+silent.marks.join(" ")+"\n"+silent.output);
      // A red replay: each capture is validated once, by the step, and its reporter decides from those.
      const redRun=await arm("overlap-red",red,true);
      assert.equal(redRun.status,1,redRun.output);
      assert.match(redRun.output,/test real_failure \.\.\. FAILED/);
      const processes=new Set(redRun.marks.map(file=>file.slice(file.lastIndexOf(".")+1)));
      assert.equal(processes.size,1,"only the step validated: "+redRun.marks.join(" ")+"\n"+redRun.output);
      assert.deepEqual(redRun.marks.map(file=>file.slice(0,file.lastIndexOf("."))),["binary-0.raw.gz.followed","cargo.raw.gz.complete"],
        "each capture validated once\n"+redRun.output);
      assert.deepEqual(redRun.reads.map(file=>file.slice(file.lastIndexOf(".")+1)),[...processes],
        "only the step read the declarations: its reporter decides from those it was handed\n"+redRun.output);
      // A signal to the step: it reaches each producer writing the trace, and
      // the step ends, its trace removed, only once each has ended or been
      // killed within its bound. `ready` names the step's processes to
      // signal it beside, and `check` judges its exit. Whatever happens, the
      // fixture's live processes are released and the run ends with the test.
      const awaitPid=async(what:string,file:string)=>{
        let pid:number|undefined;
        await waitFor(what,()=>{const text=existsSync(join(overlap,file))?readFileSync(join(overlap,file),"utf8"):"";pid=text?Number(text):undefined;return pid!==undefined;},{timeoutMs:300_000});
        return pid!;
      };
      // `prepare` makes what the fixture holds before the run, and returns its
      // release; `during` acts between the signal and the step's exit.
      const terminated=async(name:string,source:string,ready:(destination:string)=>Promise<number[]>,check:(destination:string,output:string)=>void,prepare?:()=>()=>void,during?:(exited:()=>boolean,output:()=>string)=>Promise<void>)=>{
        rmSync(overlap,{recursive:true,force:true});mkdirSync(overlap);
        writeFileSync(lib,source);
        const hold=prepare?.();
        const destination=join(root,name);
        const {child,ended,exited,closed,output}=startTestsHelper(root,destination,owned,"rust-inputs");
        let live:number[]=[],failure:{error:unknown}|undefined;
        try{
          // What the step said, if it never reached the state the arm signals it in.
          live=await ready(destination).catch((error:unknown)=>{throw new Error(String(error)+"\n"+output(),{cause:error});});
          child.kill("SIGTERM");
          await during?.(exited,output);
          // Its exit, not its output's close: a producer it left running holds
          // that open, and a live fixture process ends only on the release below.
          await waitFor(name+": the step ending after its SIGTERM",exited,{timeoutMs:180_000});
          assert.equal(child.exitCode,143,output());
          check(destination,output());
          assert.equal(existsSync(join(destination,"tmp","rust-inputs")),false,"the capture is removed once its producers ended\n"+output());
        }catch(error){failure={error};}
        try{
          writeFileSync(join(overlap,"release"),"");hold?.();
          for(const pid of live)await waitFor(name+": fixture process "+pid+" ended",()=>!alive(pid),{timeoutMs:120_000});
          await waitFor(name+": the step's output closed",closed,{timeoutMs:300_000});
          await ended;
        }catch(error){
          if(!failure)throw error;
          t.diagnostic(name+" cleanup: "+String(error));
        }
        if(failure)throw failure.error;
      };
      // A replay that ends on its signal is joined: the step ends after it.
      await terminated("overlap-terminated",cleanLib+liveTest,async()=>{
        const replay=await awaitPid("overlap-terminated: the live replay running","live");
        await waitFor("overlap-terminated: a coverage worker following the live replay's capture",()=>readdirSync(overlap).some(followed),{timeoutMs:120_000});
        return [replay];
      },(_,output)=>{
        assert.equal(alive(Number(readFileSync(join(overlap,"live"),"utf8"))),false,"the step ended before the replay it ran\n"+output);
        assert.doesNotMatch(output,/not closed/,output);
      });
      // A replay whose binary leaves a descendant running past its signal
      // keeps its observer draining: the replay's own bound kills the
      // observer and names the replay, before its image reader is waited
      // for, and well inside the step's bound on tests.mjs. The descendant
      // reads a FIFO the fixture holds open, and ends once the fixture
      // closes it, whether or not its observer is still there.
      const lingering='\n#[test] fn lingering_replay() {\n    let overlap = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/overlap"));\n    if !overlap.exists() { return; }\n'
        +'    let descendant = std::process::Command::new("cat").arg(overlap.join("hold")).stdout(std::process::Stdio::null()).spawn().unwrap();\n'
        +'    std::fs::write(overlap.join("descendant"), descendant.id().to_string()).unwrap();\n    std::fs::write(overlap.join("live"), std::process::id().to_string()).unwrap();\n'
        +'    while !overlap.join("release").exists() { std::thread::yield_now(); }\n}\n';
      // Released by the fixture, or once its observer is gone and a lookup is refused.
      const released='\nfn released() {\n    let release = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/overlap/release"));\n'
        +'    while let Err(error) = std::fs::metadata(release) { if error.kind() != std::io::ErrorKind::NotFound { return; } std::thread::yield_now(); }\n}\n';
      let descendant:number|undefined;
      await terminated("overlap-lingering",cleanLib+lingering,async()=>{
        descendant=await awaitPid("overlap-lingering: the replay's descendant running","descendant");
        return [await awaitPid("overlap-lingering: the live replay running","live"),descendant];
      },(_,output)=>{
        assert.match(output,/Rust test replay \S+: not closed 30 s after its SIGTERM; killed/,"the replay's own bound names it (its descendant "+(alive(descendant!)?"running":"ended")+")\n"+output);
        assert.doesNotMatch(output,/rust-inputs traced tests: not closed/,"tests.mjs ends within the step's bound\n"+output);
      },()=>{
        const fifo=join(overlap,"hold"),made=spawnTest("mkfifo",[fifo],{env:testEnvironment(),encoding:"utf8"});
        assert.equal(made.status,0,String(made.stderr));
        const held=openSync(fifo,"r+");
        return ()=>closeSync(held);
      });
      // A signal while Cargo's doctests run: tests.mjs passes it to the
      // build's observer, which writes cargo.raw.gz.pending.<its pid>, and
      // joins it before the trace is removed.
      const doctest='\n/// ```\n/// let overlap = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("overlap");\n/// if overlap.exists() {\n'
        +'///     std::fs::write(overlap.join("cargo-live"), std::process::id().to_string()).unwrap();\n///     gate_build_env::nts_overlap_released();\n/// }\n/// ```\npub fn cargo_live() {}\n'
        +'#[doc(hidden)] pub fn nts_overlap_released() { released(); }\n';
      let observer:number|undefined;
      const pendingCargo=(destination:string)=>{
        try{
          const capture=join(destination,"tmp","rust-inputs");
          for(const trace of readdirSync(capture).filter(entry=>entry.startsWith("trace-"))){
            const pending=readdirSync(join(capture,trace)).find(entry=>/^cargo\.raw\.gz\.pending\.\d+$/.test(entry));
            if(pending)return Number(pending.slice(pending.lastIndexOf(".")+1));
          }
        }catch(error){if((error as NodeJS.ErrnoException).code!=="ENOENT")throw error;}
        return undefined;
      };
      await terminated("overlap-cargo-terminated",cleanLib+released+doctest,async destination=>{
        const doctestPid=await awaitPid("overlap-cargo-terminated: the doctest running","cargo-live");
        await waitFor("overlap-cargo-terminated: the build's pending capture",()=>(observer=pendingCargo(destination))!==undefined,{timeoutMs:120_000});
        return [doctestPid];
      },(_,output)=>{
        assert.equal(alive(observer!),false,"the build's observer is joined before the step ends\n"+output);
        assert.equal(alive(Number(readFileSync(join(overlap,"cargo-live"),"utf8"))),false,"the doctest ends with its build\n"+output);
        assert.doesNotMatch(output,/not closed/,output);
      });
      // A signal once the build has ended, while its image reader still
      // drains: the build's closer owns the reader until it has joined, so the
      // step ends only after it, the trace removed. The first reader to close
      // holds on a FIFO the fixture owns, released once the signal is sent.
      const loader=join(root,"tooling/gate/rust-child-loader.ts"),loaderSource=readFileSync(loader,"utf8");
      const handshake="process.stdin.destroy();return 0;";
      assert.equal(loaderSource.split(handshake).length,2,"one drain handshake in the image reader");
      writeFileSync(loader,"import {closeSync as overlapClose,existsSync as overlapExists,openSync as overlapOpen,readFileSync as overlapRead,writeSync as overlapWrite} from 'node:fs';\n"
        +"function overlapHeld(){const directory=import.meta.dirname+'/../../overlap/',gate=directory+'reader-gate';if(!overlapExists(gate))return;let mark;"
        +"try{mark=overlapOpen(directory+'reader-held','wx');}catch{return;}overlapWrite(mark,String(process.pid));overlapClose(mark);overlapRead(gate);}\n"
        +loaderSource.replace(handshake,"process.stdin.destroy();overlapHeld();return 0;"));
      const builtDoctest='\n/// ```\n/// let overlap = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("overlap");\n/// if overlap.exists() {\n'
        +'///     std::fs::write(overlap.join("cargo-live"), std::process::id().to_string()).unwrap();\n///     gate_build_env::nts_overlap_built();\n/// }\n/// ```\npub fn cargo_built() {}\n'
        +'#[doc(hidden)] pub fn nts_overlap_built() {\n    let release = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/overlap/built"));\n'
        +'    while let Err(error) = std::fs::metadata(release) { if error.kind() != std::io::ErrorKind::NotFound { return; } std::thread::yield_now(); }\n}\n';
      let reader:number|undefined,readerAtExit:boolean|undefined;
      let releaseReader=()=>{};
      await terminated("overlap-reader-draining",cleanLib+builtDoctest,async destination=>{
        const doctestPid=await awaitPid("overlap-reader-draining: the doctest running","cargo-live");
        await waitFor("overlap-reader-draining: the build's pending capture",()=>(observer=pendingCargo(destination))!==undefined,{timeoutMs:120_000});
        writeFileSync(join(overlap,"built"),"");
        reader=await awaitPid("overlap-reader-draining: the build's image reader held after its handshake","reader-held");
        await waitFor("overlap-reader-draining: the build's observer ended",()=>!alive(observer!),{timeoutMs:120_000});
        return [doctestPid];
      },(_,output)=>{
        assert.equal(readerAtExit,undefined,"the step ended while its image reader still drained (reader "+(readerAtExit?"running":"ended")+")\n"+output);
        assert.equal(alive(reader!),false,"the build's image reader is joined before the step ends\n"+output);
        assert.doesNotMatch(output,/not closed/,output);
      },()=>{
        const fifo=join(overlap,"reader-gate"),made=spawnTest("mkfifo",[fifo],{env:testEnvironment(),encoding:"utf8"});
        assert.equal(made.status,0,String(made.stderr));
        const held=openSync(fifo,"r+");let open=true;
        releaseReader=()=>{if(open){open=false;closeSync(held);}};
        return releaseReader;
      },async exited=>{
        // Held, the reader keeps the step draining: an exit now left it running.
        await waitFor("overlap-reader-draining: the step ending while its image reader is held",exited,{timeoutMs:5_000})
          .then(()=>{readerAtExit=alive(reader!);},(error:unknown)=>{if(!/test hung waiting/.test(String(error)))throw error;});
        releaseReader();
      });
      // A signal while a replay's receipt reads its published capture's
      // terminal: a cancelled run gives no verdict, so the read stops between
      // chunks and is joined, and the step ends well inside its bound. The
      // read of a replay's capture holds on its first chunk until released.
      const observerModule=join(root,"tooling/gate/file-input-observer.ts"),observerModuleSource=readFileSync(observerModule,"utf8");
      const terminalPipeline="await pipeline(input,createGunzip(),new Writable(";
      const terminalRead=observerModuleSource.indexOf("export async function readObservationTerminal("),terminalAt=observerModuleSource.indexOf(terminalPipeline,terminalRead);
      assert.ok(terminalRead>=0&&terminalAt>terminalRead,"the terminal read's pipeline");
      writeFileSync(observerModule,"import {PassThrough as OverlapPass,Transform as OverlapTransform} from 'node:stream';\n"
        +"import {existsSync as overlapExists,watch as overlapWatch,writeFileSync as overlapMark} from 'node:fs';\n"
        +"function overlapTerminalGate(file){const directory=import.meta.dirname+'/../../overlap/';\n"
        +"  if(!/\\/binary-\\d+\\.raw\\.gz$/.test(file)||!overlapExists(directory+'terminal-gate'))return new OverlapPass();\n"
        +"  let watcher,released;\n"
        +"  return new OverlapTransform({transform(chunk,_encoding,done){\n"
        +"    released??=new Promise(resolve=>{overlapMark(directory+'terminal-reading',String(process.pid));\n"
        +"      const free=()=>{if(overlapExists(directory+'terminal-release')){watcher?.close();resolve();}};watcher=overlapWatch(directory,free);free();});\n"
        +"    void released.then(()=>done(null,chunk));},\n"
        +"    destroy(error,done){watcher?.close();done(error);}});\n}\n"
        +observerModuleSource.slice(0,terminalAt)+"await pipeline(input,overlapTerminalGate(file),createGunzip(),new Writable("
        +observerModuleSource.slice(terminalAt+terminalPipeline.length));
      await terminated("overlap-receipt-cancelled",cleanLib,async()=>{
        await awaitPid("overlap-receipt-cancelled: a replay's terminal read running","terminal-reading");
        return [];
      },(_,output)=>{
        assert.doesNotMatch(output,/not closed/,"the terminal read stops on the signal, within the step's bound\n"+output);
      },()=>{
        writeFileSync(join(overlap,"terminal-gate"),"");
        return ()=>writeFileSync(join(overlap,"terminal-release"),"");
      });
      writeFileSync(loader,loaderSource);writeFileSync(observerModule,observerModuleSource);
      writeFileSync(tests,testsSource);writeFileSync(worker,workerSource);writeFileSync(declarations,declarationsSource);
      rmSync(overlap,{recursive:true,force:true});writeFileSync(lib,red);
    }
    // Break the first pass census before replay. The child explains its early end on stderr.
    const incompleteDrain=before.replace(completion,'drained = false;\n  '+completion);
    writeFileSync(observer,incompleteDrain);
    const early = runTestsHelper(root, join(root, "incomplete-cargo-trace"));
    assert.throws(() => assertFailedReplay(early), (error: unknown) => {
      assert.ok(error instanceof assert.AssertionError);
      assert.match(error.message, /exited with status 2/);
      assert.match(error.message, /-- stdout --\n  Rust integration layout: 0 checked harnesses\n\n-- stderr --/);
      assert.match(error.message, /-- stderr --\nNOT MEASURED: Rust test inputs: Error: file input observer: incomplete census/);
      return true;
    });
    // Force incomplete facts on the first attempt as well as an incomplete
    // drain. The combined faults must preserve the Cargo owner's failed status.
    const attemptRow='  fprintf(output,\n          "{\\"kind\\":\\"attempt\\",';
    const incompleteFacts=incompleteDrain.replace(attemptRow,'  if (attempts == 0) complete = false;\n'+attemptRow);
    assert.notEqual(incompleteFacts,incompleteDrain);
    writeFileSync(observer,incompleteFacts);
    appendFileSync(join(root,'src/lib.rs'),'\n/// ```\n/// panic!("doctest-product-control");\n/// ```\npub fn failing_doc_input() {}\n');
    const doctest = runTestsHelper(root, join(root, "failed-doctest-trace"), step);
    const diagnostic = assertHelperOutcome(doctest, "failed doctest", 1, /test result: FAILED\. 1 passed; 1 failed/);
    assert.match(doctest.stdout,/test-profile workspace .* exited 101/, diagnostic);
    assert.match(doctest.stderr,/NOT MEASURED: Rust test inputs: Error: file input observer: incomplete census/, diagnostic);
    assert.equal(existsSync(stepResult),false);
  } catch (error) {
    const issue=process.env.NTS_RUST_INPUT_FAILURE_ISSUE;
    if(issue&&/^[1-9]\d*$/.test(issue)){
      const kept=retainRawCaptures(root,join(userInfo().homedir,'.cache','nts-scratch',issue));
      if(kept)t.diagnostic('Retained unexpected Rust input captures in '+kept);
    }
    throw error;
  } finally { rmSync(root, { recursive: true, force: true }); }
});

test("Cargo rebuilds pruned feature/incremental variants while build-script output stays valid", () => {
  const root = mkdtempSync(join(tmpdir(), "nts-test-cache-"));
  try {
    mkdirSync(join(root, "src"));
    writeFileSync(join(root, "Cargo.toml"), '[package]\nname="cache-control"\nversion="0.0.0"\nedition="2024"\n[features]\nother=[]\n');
    writeFileSync(join(root, "build.rs"), 'fn main() { std::fs::write(std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("private.rs"), "pub const VALUE: u8 = 7;").unwrap(); }\n');
    writeFileSync(join(root, "src/lib.rs"), 'include!(concat!(env!("OUT_DIR"), "/private.rs"));\n#[test] fn generated_value() { assert_eq!(VALUE, 7); assert!(format!("{}", std::backtrace::Backtrace::force_capture()).contains("src/lib.rs:")); }\n');
    const cargo = (args: string[], env: Record<string, string> = {}) => {
      const result = cargoSync(args, {
        cwd: root, encoding: "utf8",
        env: { ...testEnvironment(), CARGO_TARGET_DIR: join(root, "target"), CARGO_BUILD_JOBS: "1", CARGO_INCREMENTAL: "0", CARGO_PROFILE_DEV_DEBUG: "line-tables-only", CARGO_PROFILE_DEV_OPT_LEVEL: "1", CARGO_TERM_COLOR: "never", ...env },
      });
      assert.equal(result.status, 0, `${result.stdout}\n${result.stderr}`);
      return result;
    };
    const build = (features: string[] = [], env: Record<string, string> = {}) => {
      const result = cargo(["test", "--offline", "--no-run", "--message-format=json", ...features], env);
      return result.stdout.split("\n").filter(Boolean).map((line) => JSON.parse(line))
        .filter((event) => event.reason === "compiler-artifact" && event.profile.test && event.executable)
        .map((event) => event.executable);
    };
    const old = build([], { CARGO_INCREMENTAL: "1" });
    assertFixtureToolchain(root);
    const oldIncremental = build(["--features", "other"], { CARGO_INCREMENTAL: "1" });
    const current = build(["--features", "other"]);
    assert.equal(old.length, 1);
    assert.equal(current.length, 1);
    assert.notEqual(old[0], current[0]);
    assert.notEqual(oldIncremental[0], current[0]);
    const profile = dirname(dirname(current[0]));
    const outputs = readdirSync(join(profile, "build"))
      .map((dir) => join(profile, "build", dir, "out/private.rs")).filter(existsSync);
    assert.ok(outputs.length > 0, "a real build script produced private.rs");
    const before = outputs.map((path) => readFileSync(path, "utf8"));
    const outsideLink = join(root, "linked-test");
    linkSync(old[0], outsideLink);
    assert.equal(pruneTestArtifacts(current).binaries, 1, "prune the old incremental variant, keep hardlinked executables");
    assert.equal(existsSync(oldIncremental[0]), false);
    rmSync(outsideLink);
    const sidecar = old[0] + ".d";
    assert.ok(existsSync(sidecar));
    assert.equal(pruneTestArtifacts(current).binaries, 1);
    assert.equal(existsSync(old[0]), false);
    assert.equal(existsSync(sidecar), false);
    assert.ok(existsSync(current[0]));
    assert.deepEqual(outputs.map((path) => readFileSync(path, "utf8")), before);
    const warm = cargo(["test", "--offline", "--features", "other"]);
    assert.doesNotMatch(warm.stderr, /Compiling cache-control/, "the current variant stays incremental");
    assert.match(warm.stdout, /1 passed; 0 failed/);
    cargo(["test", "--offline"], { CARGO_INCREMENTAL: "1" }); // Missing old executable must rebuild.
    assert.ok(existsSync(old[0]));
    rmSync(old[0]);
    symlinkSync(current[0], old[0]);
    assert.equal(pruneTestArtifacts(current).binaries, 0, "keep symlinks");

  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});
