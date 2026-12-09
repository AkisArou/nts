import assert from "node:assert/strict";
import {reconcileRun,runEvidence} from "../conformance/terminal-verdict.ts";
import {spawn} from "node:child_process";
import {once} from "node:events";
import {existsSync,mkdirSync,readFileSync,rmSync,writeFileSync} from "node:fs";
import {join} from "node:path";
import {test,type TestContext} from "node:test";
import {assignTestValues,fixtureEnvironment} from "./test-environment.ts";
import {gateEnvironment} from "./canonical-environment.ts";
import {ENVIRONMENT_CONTEXT} from "../differential/oracle-seal/main.ts";
import {copyModuleClosure} from "./module-closure-fixture.ts";
import {completedStep,readStepInstrument} from "./step-result.ts";
import {testScratch} from "./test-scratch.ts";
import {waitFor} from "./test-wait.ts";

const held="test/staging/sm/String/string-upper-lower-mapping.js";
const manager="systemd user bus unreachable during test/harness resident-slice self-checks";
const step="test262-census-llvm",attempt="census-control";
const dirs=["test/language","test/built-ins","test/annexB","test/staging","test/harness"];

function census(t:TestContext,mode:"stream"|"hold"|"instrument"|"pass"){
  const root=testScratch(t,"census-step"),calls=join(root,"calls"),receipt=join(root,"step.json"),release=join(root,"release");
  copyModuleClosure(["tooling/census/step262.ts"],root);
  mkdirSync(join(root,"third_party/test262/.git"),{recursive:true});
  writeFileSync(join(root,"tooling/census/conformance262.ts"),`
import {appendFileSync,existsSync,watch} from "node:fs";
import {UserBusUnreachableError} from "../differential/command-entry/host-state.ts";
import {durableRecord} from "../gate/durable-record.ts";
import "../gate/step-result.ts";

const mode=${JSON.stringify(mode)};
const arg=name=>process.argv.includes(name)?process.argv[process.argv.indexOf(name)+1]:null;
const under=arg("--under"),evidence=arg("--step-evidence");
appendFileSync(${JSON.stringify(calls)},JSON.stringify({under,jobs:arg("--jobs"),evidence,report:arg("--report"),
  receipt:process.env.NTS_GATE_STEP_RESULT})+"\\n");
if(mode==="stream"&&under==="test/language"){
  console.log("  500/1000 attempted (50.0/s)");
  const release=${JSON.stringify(release)};
  if(!existsSync(release))await new Promise(resolve=>{
    const check=()=>{if(existsSync(release)){watcher.close();resolve();}};
    const watcher=watch(${JSON.stringify(root)},check);check();
  });
  durableRecord(evidence,{failures:[{kind:"record-comparison",subject:"test/language/a.js",reason:"REGRESSED: the fixture case changed"}],holds:[],instruments:[]});
  console.error("  REGRESSED: the fixture case changed");
  process.exitCode=1;
}else if(under==="test/staging"&&mode==="hold"){
  const path=${JSON.stringify(held)},reason="emit stopped making progress";
  durableRecord(evidence,{failures:[],holds:[{path,reason,kind:"hung"}],instruments:[]});
  console.log("  INSTRUMENT HOLD: "+path+": "+reason);
  process.exitCode=124;
}else if(under==="test/harness"&&mode==="instrument"){
  throw new UserBusUnreachableError("tooling-setup",${JSON.stringify(manager)});
}else{
  durableRecord(evidence,{failures:[],holds:[],instruments:[]});
  console.log("  pass-count: 1");
}
`);
  // step262.ts is a gate step: its directories run inside a canonical gate
  // environment, which this fixture owns unless a test removes it.
  let canonical:NodeJS.ProcessEnv|undefined;
  const start=(run?:string,route:"--check"|"--recorded"="--check",selection:readonly string[]=[],gate=true)=>{
    rmSync(calls,{force:true});
    rmSync(receipt,{force:true});
    canonical??=gateEnvironment(fixtureEnvironment(t),{run:join(root,"canonical"),standalone:true}).env;
    const env={...gate?canonical:fixtureEnvironment(t)};
    assignTestValues(env,{NTS_GATE_RUN_DIR:run,NTS_GATE_STEP:step,NTS_GATE_STEP_ATTEMPT:attempt,NTS_GATE_STEP_RESULT:receipt});
    if(!gate)delete env[ENVIRONMENT_CONTEXT];
    const child=spawn(process.execPath,[join(root,"tooling/census/step262.ts"),route,"llvm","24",...selection],{
      cwd:root,env,stdio:["ignore","pipe","pipe"],
    });
    let text="";
    child.stdout.on("data",data=>{text+=data;});
    child.stderr.on("data",data=>{text+=data;});
    const done=once(child,"close");
    t.after(async()=>{if(child.exitCode===null)writeFileSync(release,"released");await done;});
    return {child,done,output:()=>text};
  };
  return {start,release,root,receipt,calls:()=>readFileSync(calls,"utf8").trim().split("\n").map(line=>JSON.parse(line))};
}

test("the wide census streams progress and continues after a directory fails",async t=>{
  const fixture=census(t,"stream");
  const {child,done,output}=fixture.start();
  await waitFor("progress from the unfinished census",()=>output().includes("500/1000 attempted"),{stopped:()=>child.exitCode!==null?output():undefined});
  assert.equal(child.exitCode,null,"progress arrived before the directory completed");
  assert.equal(existsSync(fixture.receipt),false);
  writeFileSync(fixture.release,"released");
  assert.deepEqual(await done,[1,null],output());
  assert.match(output(),/REGRESSED: the fixture case changed/);
  assert.match(output(),/not held to their records on llvm: test\/language/);
  assert.deepEqual(fixture.calls().map(call=>call.under),dirs);
});

test("each census directory has private evidence and its report path depends on the route",async t=>{
  const fixture=census(t,"pass"),folder=join(fixture.root,"run folder");
  for(const [run,route] of [[folder,"--check"],[undefined,"--check"],[folder,"--recorded"]] as const){
    const {done,output}=fixture.start(run,route);
    assert.deepEqual(await done,[0,null],output());
    const calls=fixture.calls();
    assert.deepEqual(calls.map(call=>call.under),dirs);
    assert.deepEqual(calls.map(call=>call.jobs),Array(5).fill("8"));
    for(const field of ["receipt","evidence"]){
      const privatePaths=new Set(calls.map(call=>call[field]));
      assert.equal(privatePaths.size,5);
      assert.ok([...privatePaths].every(path=>path&&path!==fixture.receipt&&!existsSync(path)));
    }
    assert.deepEqual(calls.map(call=>call.report),run&&route==="--check"
      ?["language","builtins","annexb","staging","harness"].map(slice=>join(run,"test262-census","llvm",slice+".json"))
      :Array(5).fill(null));
  }
});

test("the census selects the same directory by slice name and record path",async t=>{
  const fixture=census(t,"pass"),record="results/test262/llvm/staging.tsv";
  for(const input of ["staging",record]){
    const {done,output}=fixture.start(undefined,"--check",[input]);
    assert.deepEqual(await done,[0,null],output());
    assert.ok(output().includes(`against ${record}:`),output());
    assert.deepEqual(fixture.calls().map(call=>call.under),["test/staging"]);
  }
});

test("the census refuses invalid and repeated record selections before running a directory",async t=>{
  const fixture=census(t,"pass"),language="results/test262/llvm/language.tsv";
  for(const [selection,reason] of [
    [["results/test262/llvm/unknown.tsv"],"unknown test262 record for llvm: results/test262/llvm/unknown.tsv"],
    [["results/test262/c/language.tsv"],"unknown test262 record for llvm: results/test262/c/language.tsv"],
    [[language,language],`repeated test262 record: ${language}`],
    [["language",language],`repeated test262 record: ${language}`],
  ] as const){
    const {done,output}=fixture.start(undefined,"--recorded",selection);
    assert.deepEqual(await done,[1,null],output());
    assert.ok(output().includes(reason),output());
    assert.equal(existsSync(fixture.receipt),false);
  }
});

test("outside a gate the step refuses before any directory runs, naming the standalone route",async t=>{
  const fixture=census(t,"pass");
  const {done,output}=fixture.start(undefined,"--recorded",["staging","harness"],false);
  assert.deepEqual(await done,[2,null],output());
  assert.ok(output().includes(`REFUSED: step262.ts runs a gate step and needs the gate's environment (${ENVIRONMENT_CONTEXT})`),output());
  for(const [under,slice] of [["test/staging","staging"],["test/harness","harness"]])
    assert.ok(output().includes(`node tooling/census/conformance262.ts --backend llvm --under ${under} --recorded results/test262/llvm/${slice}.tsv`),output());
  assert.doesNotMatch(output(),/^  reconciled$/m);
  assert.equal(existsSync(join(fixture.root,"calls")),false,"no census directory started");
  assert.equal(existsSync(fixture.receipt),false);
});

test("census holds alone yield NOT RUN",async t=>{
  const fixture=census(t,"hold");
  const {done,output}=fixture.start();
  assert.deepEqual(await done,[124,null],output());
  const frame=readStepInstrument(fixture.receipt,step,attempt)!;
  assert.equal(frame.kind,"hung");
  assert.equal(completedStep(124,null,output(),frame).verdict,"NOT RUN");
});

test("a census user-manager failure alone yields INSTRUMENT",async t=>{
  const fixture=census(t,"instrument");
  const {done,output}=fixture.start();
  assert.deepEqual(await done,[2,null],output());
  const frame=readStepInstrument(fixture.receipt,step,attempt)!;
  assert.equal(frame.kind,"user-manager");
  assert.equal(completedStep(2,null,output(),frame).verdict,"INSTRUMENT");
});

test("completed census failures take precedence over every mix of holds and infrastructure receipts",()=>{
  const observations=["pass","record-comparison","evidence-override-audit","self-check","hold","manager failure"] as const;
  const combinations=Array.from({length:dirs.length}).reduce<(typeof observations[number])[][]>(
    mixes=>mixes.flatMap(mix=>observations.map(observation=>[...mix,observation])),[[]]);
  for(const mix of combinations){
    const evidence=runEvidence();
    for(const [i,result] of mix.entries()){
      const subject=dirs[i]!;
      switch(result){
        case "pass": break;
        case "hold": evidence.holds.push({path:subject,reason:"stopped making progress",kind:"hung"}); break;
        case "manager failure": evidence.instruments.push({kind:"user-manager",reason:subject}); break;
        default: evidence.failures.push({kind:result,subject,reason:"completed failure"});
      }
    }
    const terminal=reconcileRun(evidence);
    const completedFailures=mix.filter(result=>result==="record-comparison"||result==="evidence-override-audit"||result==="self-check").length;
    assert.equal(terminal.completedFailures,completedFailures,mix.join(", "));
    assert.equal(terminal.verdict,completedFailures?"FAIL":mix.includes("hold")?"NOT RUN":mix.includes("manager failure")?"INSTRUMENT":"PASS",mix.join(", "));
  }
});
