import assert from "node:assert/strict";
import {mkdirSync, readFileSync, writeFileSync} from "node:fs";
import {join} from "node:path";
import {test} from "node:test";
import {ENVIRONMENT_CONTEXT} from "../differential/oracle-seal/main.ts";
import {framedFailureEvidence,framedFailureIdentity} from "./failure-identity.ts";
import {generatedJavaScript} from "./generated-javascript.ts";
import {gitArguments} from "./git-arguments/main.ts";
import {copyModuleClosure} from "./module-closure-fixture.ts";
import {fixtureInput} from "./reader-inputs/main.ts";
import {writeFailedReplayTargets} from "./rust-test-inputs.ts";
import {completedStep,DIAGNOSTIC_ONLY_PREFIX,instrumentPolicy,readStepInstrument} from "./step-result.ts";
import {fixtureEnvironment} from "./test-environment.ts";
import {testScratch} from "./test-scratch.ts";
import {spawnTest} from "./test-wait.ts";

const entry=fixtureInput(new URL("./rust-inputs.ts",import.meta.url),{dataNamespaces:{}});
const step="rust-inputs";

test("rust-inputs reports one frame for the traced replay and coverage verdicts",t=>{
  const root=testScratch(t,"rust-inputs-reporter"), tooling=join(root,"tooling/gate");
  const env=fixtureEnvironment(t);
  copyModuleClosure([entry],root);
  const writer=join(tooling,"durable-record.ts");
  const source=readFileSync(writer,"utf8");
  const writeSite="writeFileSync(record.file!,bytes);publish(record);";
  assert.equal(source.split(writeSite).length,2,"the fixture must intercept the durable write once");
  writeFileSync(writer,source.replace(writeSite,`
    if(path.endsWith("/rust-inputs.coverage.json")&&process.env.COVERAGE_WRITE_FAULT){
      throw Object.assign(new Error("coverage write failed (quoted diagnostic: No space left on device)"),{code:process.env.COVERAGE_WRITE_FAULT});
    }
    ${writeSite}
  `));
  const instrumentWriter=join(root,"tooling/differential/command-entry/instrument.ts");
  const instrumentSource=readFileSync(instrumentWriter,"utf8");
  const instrumentWrite="writeFileSync(temporary,JSON.stringify(result)+'\\n');";
  assert.equal(instrumentSource.split(instrumentWrite).length,2,"intercept the real instrument publisher's write once");
  writeFileSync(instrumentWriter,instrumentSource.replace("export function publishInstrumentResult","let firstWrite=true;\nexport function publishInstrumentResult").replace(instrumentWrite,`
    if(path.endsWith("/rust-inputs.instrument.json")&&process.env.INSTRUMENT_WRITE_FAULT&&firstWrite){
      firstWrite=false;
      throw Object.assign(new Error("No space left on device writing rust-inputs.instrument.json"),{code:"ENOSPC"});
    }
    ${instrumentWrite}
    if(process.env.COVERAGE_NESTED_PUBLICATION)console.error("fixture instrument written: "+result.kind);
  `));
  const initialized=spawnTest("git",gitArguments(["init","--quiet"]),{cwd:root,env,encoding:"utf8"});
  assert.equal(initialized.status,0,initialized.stderr);
  writeFileSync(join(tooling,"tests.mjs"),generatedJavaScript(`
import {writeFailedReplayTargets} from "./rust-test-inputs.ts";
import {publishToolingFailure,ToolingInstrumentError} from "./step-result.ts";
const trace=process.env.NTS_RUST_INPUT_TRACE;
switch(process.env.REPLAY_FIXTURE){
  case "held":
    publishToolingFailure(new ToolingInstrumentError("tooling-setup","fixture observer could not drain"));
    process.exitCode=2;
    break;
  case "malformed":
    writeFailedReplayTargets(trace,["/wrong-tree"]);
    process.exitCode=1;
    break;
  case "failed":
    writeFailedReplayTargets(trace,["src/other.rs","src/lib.rs","src/lib.rs"]);
  case "missing":
    process.stdout.write("test a_case_in_the_diagnostic ... FAILED\\n1 failed\\n");
    process.exitCode=1;
}
`));
  writeFileSync(join(tooling,"rust-input-coverage.ts"),generatedJavaScript(`
export function traceCaptures(){return [];}
export function traceObserver(){throw Error("fixture runs announce no capture");}
export function traceCapture(){throw Error("fixture runs announce no capture");}
export function captureJob(){throw Error("fixture runs announce no capture");}
export function captureJobCost(){return ()=>0;}
export async function validateCoverageCaptures(){return [];}
export function trackedPaths(){return {};}
export function testReach(){return [];}
export function describeCoverage(){return [];}
export async function coverageOfCaptures(){
  const paths=JSON.parse(process.env.COVERAGE_FIXTURE);
  return {missed:paths.map(path=>({path})),reached:[],untracked:[],explained:[],captures:[]};
}
`));
  writeFileSync(join(tooling,"rust-input-declarations.ts"),generatedJavaScript(`
import {ToolingInstrumentError,publishToolingFailure} from "./step-result.ts";
export function declaredRustInputs(){
  if(JSON.parse(process.env.COVERAGE_FIXTURE)===null){
    const error=new ToolingInstrumentError("tooling-setup","fixture coverage declaration is missing\\nNo space left on device writing validation evidence");
    if(process.env.COVERAGE_NESTED_PUBLICATION){
      const credentials=["NTS_GATE_STEP_RESULT","NTS_GATE_STEP","NTS_GATE_STEP_ATTEMPT"];
      const owned=JSON.parse(process.env.${ENVIRONMENT_CONTEXT}).owned;
      console.error("fixture coverage credentials: "+JSON.stringify(credentials.filter(name=>process.env[name]||owned[name])));
      publishToolingFailure(error);
    }
    throw error;
  }
  return new Map();
}
`));
  function run(arm:string,replay:string,paths:string[]|null,options:{stale?:true;writeFault?:"ENOSPC"|"EACCES";instrumentFault?:true;nestedPublication?:true}={}){
    const run=join(root,arm),temporary=join(run,"tmp"),capture=join(temporary,step);
    const receipt=join(run,"rust-inputs.instrument.json");
    mkdirSync(temporary,{recursive:true});
    if(options.stale)writeFailedReplayTargets(join(capture,"trace-stale"),["src/stale.rs"]);
    const result=spawnTest(process.execPath,[join(tooling,"rust-inputs.ts")],{cwd:root,encoding:"utf8",env:{
      ...env,[ENVIRONMENT_CONTEXT]:JSON.stringify({temporary:{path:temporary},report:{version:1,host:{},ambient:{}},
        owned:{NTS_GATE_STEP_RESULT:receipt,NTS_GATE_STEP:step,NTS_GATE_STEP_ATTEMPT:arm}}),
      NTS_GATE_RUN_DIR:run,NTS_GATE_STEP:step,NTS_GATE_STEP_ATTEMPT:arm,NTS_GATE_STEP_RESULT:receipt,
      NTS_GATE_STEP_DISK:JSON.stringify({path:capture,id:arm}),REPLAY_FIXTURE:replay,COVERAGE_FIXTURE:JSON.stringify(paths),
      COVERAGE_WRITE_FAULT:options.writeFault,
      INSTRUMENT_WRITE_FAULT:options.instrumentFault?"1":undefined,COVERAGE_NESTED_PUBLICATION:options.nestedPublication?"1":undefined,
    }});
    assert.ifError(result.error);
    assert.equal(result.signal,null,result.stderr);
    return {...result,rows:framedFailureIdentity(step,result.stdout),instrument:readStepInstrument(receipt,step,arm)};
  }
  const replay=run("replay","failed",[]);
  assert.equal(replay.status,1,replay.stderr);
  assert.deepEqual(replay.rows,['["target","src/lib.rs"]','["target","src/other.rs"]'],replay.stdout);
  assert.ok(replay.rows);
  const coverage=run("coverage","green",["data/z","data/a","data/z",""]);
  assert.equal(coverage.status,1,coverage.stderr);
  assert.deepEqual(coverage.rows,['["path","."]','["path","data/a"]','["path","data/z"]']);
  const both=run("both","failed",["data/a"]);
  assert.equal(both.status,1,both.stderr);
  assert.deepEqual(both.rows,['["path","data/a"]',...replay.rows]);
  const failedInstrument=run("red-instrument-write","failed",null,{instrumentFault:true});
  const failedOutput=failedInstrument.stdout+failedInstrument.stderr;
  const failedVerdict=completedStep(failedInstrument.status,failedInstrument.signal,failedOutput,failedInstrument.instrument);
  assert.equal(failedVerdict.verdict,"FAIL",`${failedInstrument.instrument?.kind??failedVerdict.reason}\n${failedOutput}`);
  assert.equal(failedInstrument.instrument,undefined);
  assert.equal(failedInstrument.status,1);
  assert.deepEqual(framedFailureEvidence(step,failedInstrument.stdout),{rows:replay.rows,unmeasuredKinds:["path"]});
  assert.match(failedInstrument.stderr,/No space left on device/);
  assert.ok(failedInstrument.stderr.split("\n").includes(DIAGNOSTIC_ONLY_PREFIX+"rust-inputs instrument unwritten: ENOSPC"));
  const replayWithCoverageFault=run("replay-coverage-fault","failed",null,{nestedPublication:true});
  assert.equal(replayWithCoverageFault.status,1,replayWithCoverageFault.stderr);
  assert.match(replayWithCoverageFault.stderr,/NOT MEASURED: rust-inputs coverage: [\s\S]*fixture coverage declaration is missing/);
  assert.deepEqual(framedFailureEvidence(step,replayWithCoverageFault.stdout),{rows:replay.rows,unmeasuredKinds:["path"]});
  assert.equal(replayWithCoverageFault.instrument?.verdict,"FAIL");
  assert.equal(replayWithCoverageFault.instrument?.kind,"completed-regression");
  assert.equal(replayWithCoverageFault.instrument?.completedFailures,2);
  assert.equal(completedStep(replayWithCoverageFault.status,replayWithCoverageFault.signal,
    replayWithCoverageFault.stdout+replayWithCoverageFault.stderr,replayWithCoverageFault.instrument).verdict,"FAIL");
  // Its setup fails twice: beside the tests, in a worker that holds no step
  // instrument, and again in the reporter. Neither publishes; the reporter's
  // completed regression is the only verdict.
  assert.ok(replayWithCoverageFault.stderr.split("\n").some(line=>line.startsWith(DIAGNOSTIC_ONLY_PREFIX+"rust-inputs: nothing is validated beside the tests: ")),replayWithCoverageFault.stderr);
  assert.deepEqual(replayWithCoverageFault.stderr.match(/fixture coverage credentials: \S+/g),["fixture coverage credentials: []","fixture coverage credentials: []"]);
  assert.deepEqual(replayWithCoverageFault.stderr.match(/fixture instrument written: \S+/g),["fixture instrument written: completed-regression"]);
  const coverageFault=run("green-coverage-fault","green",null);
  assert.equal(coverageFault.status,2,coverageFault.stderr);
  assert.equal(coverageFault.instrument?.verdict,"INSTRUMENT");
  assert.match(coverageFault.instrument?.reason??"",/fixture coverage declaration is missing/);
  assert.doesNotMatch(coverageFault.stdout,/^nts failure identity /m);
  const diskFull=run("green-disk-full","green",[],{writeFault:"ENOSPC"});
  assert.equal(diskFull.instrument?.kind,"disk-full",diskFull.stderr);
  assert.deepEqual(instrumentPolicy(diskFull.instrument?.kind),{verdict:"INSTRUMENT",disposition:"retry"});
  assert.doesNotMatch(diskFull.stdout,/^nts failure identity /m);
  const denied=run("green-write-denied","green",[],{writeFault:"EACCES"});
  assert.equal(denied.status,2,denied.stderr);
  assert.equal(denied.instrument?.kind,"tooling-setup");
  assert.equal(denied.instrument?.verdict,"INSTRUMENT");
  assert.doesNotMatch(denied.stdout,/^nts failure identity /m);
  const replayWithDiskFull=run("red-disk-full","failed",["data/a"],{writeFault:"ENOSPC"});
  assert.equal(replayWithDiskFull.status,1,replayWithDiskFull.stderr);
  assert.equal(replayWithDiskFull.instrument?.kind,"completed-regression");
  assert.equal(replayWithDiskFull.instrument?.verdict,"FAIL");
  assert.deepEqual(framedFailureEvidence(step,replayWithDiskFull.stdout),{rows:replay.rows,unmeasuredKinds:["path"]});
  const green=run("green","green",[]);
  assert.equal(green.status,0,green.stderr);
  assert.doesNotMatch(green.stdout,/^nts failure identity /m);
  const held=run("hold","held",[]);
  assert.equal(held.status,2,held.stderr);
  assert.equal(held.instrument?.verdict,"INSTRUMENT");
  assert.equal(held.instrument?.reason,"fixture observer could not drain");
  assert.doesNotMatch(held.stdout,/^nts failure identity /m);
  for(const arm of ["missing","malformed"]){
    const unknown=run(arm,arm,["data/a"],{stale:true});
    assert.equal(unknown.status,1,unknown.stderr);
    assert.match(unknown.stderr,/rust-inputs: no failed replay target identity: .*failed-replay-targets\.json/);
    assert.doesNotMatch(unknown.stdout,/^nts failure identity /m);
  }
});
