import {scriptedCommand,commandSample,commandObservationFixture} from './command-observations-fixture.ts';
import type {CommandSample} from './command-liveness.ts';
import type {ActiveResult} from './active-command.ts';
import {fixtureEnvironment} from "./test-environment.ts";
// A case's bound under the shared supervisor: its compile past its own-CPU
// bound timed out, which is an outcome and never published as a hold; past the
// group's budget, or silent, it measured nothing (active-command.ts,
// case-bound.ts).
//
//   node --test tooling/gate/case-bound.test.ts
import assert from "node:assert/strict";
import {spawnSync} from "node:child_process";
import { existsSync, readFileSync,writeFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { activeCommand, COMMAND_CPU_BUDGET_SECONDS, COMPILE_CPU_BOUND_SECONDS } from "./active-command.ts";
import { CASE_TIMEOUT_EXIT, CASE_UNMEASURED_EXIT, parseCaseBound, runCaseBound, type CaseBoundArguments } from "./case-bound.ts";
import { testScratch } from "./test-scratch.ts";
import {prepareChildObserver} from './child-rusage.ts';
import {readBuildUsage} from './build-usage.ts';

const observed=(samples:readonly CommandSample[],output:Partial<ActiveResult>={}):typeof activeCommand=>async(command,_args,options)=>{
  assert.equal(options.env.NTS_GATE_STEP_RESULT,undefined,'the case owns its diagnostic frame');
  return scriptedCommand(command,options,samples,output);
};
const bound=(values={})=>({cpuSeconds:60,idleMs:300,command:'compiler',args:[],...values});

function frame(t: { after: (fn: () => void) => void }) {
  const dir = testScratch(t, "case-bound");
  const path = join(dir, "result.json");
  return { path, env: { ...fixtureEnvironment(t), NTS_GATE_STEP_RESULT: path, NTS_GATE_STEP: "dex", NTS_GATE_STEP_ATTEMPT: "one" },
    read: () => existsSync(path) ? JSON.parse(readFileSync(path, "utf8")) as { kind: string; verdict: string } : null };
}

function assertExit(actual:number|null,expected:number,diagnostic:string,f:ReturnType<typeof frame>){
  if(actual!==expected){
    const receipt=f.read();
    assert.equal(actual,expected,`exit ${actual}, expected ${expected}\nstep receipt: ${JSON.stringify(receipt)}\n${diagnostic||'(no diagnostic output)'}`);
  }
}

async function expectCaseExit(f:ReturnType<typeof frame>,expected:number,options:CaseBoundArguments,run:typeof activeCommand){
  let stdout='',stderr='';
  const actual=await runCaseBound(options,f.env,{out:text=>{stdout+=text;},err:text=>{stderr+=text;}},run);
  assertExit(actual,expected,stderr,f);
  return {stdout,stderr};
}

test("a compile past its own-CPU bound timed out: stopped, and nothing published for the step", async t => {
  const f=frame(t);
  const {stderr}=await expectCaseExit(f,CASE_TIMEOUT_EXIT,bound({ownCpuSeconds:0.3}),observed([commandSample(300,{own:30,busy:true})]));
  assert.match(stderr,/used its 0\.3 s CPU bound: its own CPU reached/);
  assert.equal(f.read(),null,'a timeout is the case outcome, not a hold');
  assert.ok(COMPILE_CPU_BOUND_SECONDS===600&&COMPILE_CPU_BOUND_SECONDS<COMMAND_CPU_BUDGET_SECONDS);
});

test("the bound is the command's own CPU: a child's CPU reaches only the group's budget, which is unmeasured", async t => {
  const f=frame(t);
  await expectCaseExit(f,CASE_UNMEASURED_EXIT,bound({ownCpuSeconds:0.3,cpuSeconds:1}),observed([commandSample(300,{cpu:100,own:0,busy:true,processOwn:{pid:71,cpu:100}})]));
  assert.equal(f.read()?.kind,'runaway');
});

test("a build bounds each process's own CPU, so a waiting driver cannot hide a spinning linker", async t => {
  const f=frame(t);
  const {stderr}=await expectCaseExit(f,CASE_TIMEOUT_EXIT,bound({eachProcessCpuSeconds:0.3}),observed([commandSample(300,{cpu:30,own:0,busy:true,processOwn:{pid:71,cpu:30}})]));
  assert.match(stderr,/used its 0\.3 s CPU bound: process 71 own CPU reached/);
  assert.equal(f.read(),null,'a build timeout is a recorded case failure, never a step hold');
});

test("the build bound does not add together different processes' own CPU", async t => {
  const f=frame(t);
  await expectCaseExit(f,0,bound({eachProcessCpuSeconds:0.3}),observed([commandSample(300,{cpu:60,own:0,busy:true,processOwn:{pid:71,cpu:20}})]));
  assert.equal(f.read(),null);
});

test("the helper's exits: the command's own, 125 for a timeout, 124 for what it could not measure", async t => {
  const f=frame(t);
  const {stdout}=await expectCaseExit(f,3,bound(),observed([],{status:3,stdout:'said\n'}));
  assert.equal(stdout,'said\n');
  await expectCaseExit(f,128+15,bound(),observed([],{status:null,signal:'SIGTERM'}));
  const {stderr}=await expectCaseExit(f,CASE_TIMEOUT_EXIT,bound({ownCpuSeconds:0.3}),observed([commandSample(300,{own:30})]));
  assert.match(stderr,/^timed out: .*used its 0\.3 s CPU bound/);assert.equal(f.read(),null);
  await expectCaseExit(f,CASE_UNMEASURED_EXIT,bound(),observed([commandSample(300)]));
  assert.deepEqual([f.read()?.kind,f.read()?.verdict],['hung','NOT RUN']);
  await expectCaseExit(f,CASE_UNMEASURED_EXIT,bound(),observed([],{error:new Error('missing executable')}));
  assert.deepEqual([f.read()?.kind,f.read()?.verdict],['tooling-setup','INSTRUMENT']);
});

test("the helper's arguments", () => {
  assert.deepEqual(parseCaseBound(["--compile", "--", "nts", "emit-jvm", "x"]),
    { ownCpuSeconds: COMPILE_CPU_BOUND_SECONDS, cpuSeconds: COMMAND_CPU_BUDGET_SECONDS, idleMs: 5 * 60_000, command: "nts", args: ["emit-jvm", "x"] });
  assert.deepEqual(parseCaseBound(["--build", "--", "clang++", "a.o"]),
    { eachProcessCpuSeconds: COMPILE_CPU_BOUND_SECONDS, cpuSeconds: COMMAND_CPU_BUDGET_SECONDS, idleMs: 5 * 60_000, command: "clang++", args: ["a.o"] });
  assert.deepEqual(parseCaseBound(["--cpu", "14400", "--idle", "1800", "--", "node", "r.ts"]),
    { cpuSeconds: 14400, idleMs: 1_800_000, command: "node", args: ["r.ts"] });
  for (const bad of [[], ["--", ], ["nts"], ["--cpu", "0", "--", "x"], ["--idle", "soon", "--", "x"], ["--wall", "1", "--", "x"]]) {
    assert.throws(() => parseCaseBound(bad));
  }
});

test("supervisor receipts start on their own line after unterminated tool stderr",async t=>{
  const f=frame(t);
  for(const mode of ['spin','idle']){
    const run=observed([commandSample(300,{own:mode==='spin'?30:0})],{stderr:'partial diagnostic'});
    const {stderr}=await expectCaseExit(f,mode==='spin'?CASE_TIMEOUT_EXIT:CASE_UNMEASURED_EXIT,bound({ownCpuSeconds:0.3}),run);
    assert.match(stderr,mode==='spin'?/partial diagnostic\ntimed out: /:/partial diagnostic\nnot measured: /);
  }
});

test("supervisor receipts remain anchored after unterminated stdout in merged shell output", t => {
  const f=frame(t),env={...f.env};
  for(const key of ["NODE_TEST_CONTEXT","NODE_CHANNEL_FD","NODE_CHANNEL_SERIALIZATION_MODE"])delete env[key];
  for(const mode of ["spin","idle"]) {
    const fixtureModule=new URL('./command-observations-fixture.ts',import.meta.url).href;
    const options=bound({ownCpuSeconds:0.3});
    const script=`import {runCaseBound} from ${JSON.stringify(new URL('./case-bound.ts',import.meta.url).href)};
import {scriptedCommand,commandSample} from ${JSON.stringify(fixtureModule)};
const run=async(command,args,options)=>scriptedCommand(command,options,[commandSample(300,{own:${mode==='spin'?30:0}})],{stdout:'partial stdout'});
process.exitCode=await runCaseBound(${JSON.stringify(options)},process.env,undefined,run);`;
    const result=spawnSync("sh",["-c",'exec "$@" 2>&1',"merged-bound",process.execPath,"--input-type=module","-e",script],{env,encoding:"utf8"});
    assertExit(result.status,mode==="spin"?CASE_TIMEOUT_EXIT:CASE_UNMEASURED_EXIT,result.stdout+result.stderr,f);
    assert.equal(result.stderr,"");
    assert.match(result.stdout,mode==="spin"?/partial stdout\ntimed out: /:/partial stdout\nnot measured: /);
  }
});

test('build usage retains exact completed CPU and original streams and exits',async t=>{
  const f=frame(t),directory=join(f.path,'..'),prepared=prepareChildObserver(directory,f.env);
  assert.ok(prepared.observer,prepared.error??'the owned waited-child observer was prepared');
  for(const status of [0,7]){
    const report=join(directory,'usage-'+status+'.json');
    const args=['-e',"let x=0;for(let i=0;i<5e6;i++)x^=i;process.stdout.write('answer:'+x);process.stderr.write('diagnostic');process.exitCode="+status];
    // The real child and waited observer complete without any liveness samples.
    const {observations}=commandObservationFixture();
    const {stdout,stderr}=await expectCaseExit(f,status,bound({command:process.execPath,args,eachProcessCpuSeconds:600,
      usage:{observer:prepared.observer,report}}),(command,args,options)=>activeCommand(command,args,{...options,observations}));
    assert.equal(stdout,'answer:0');assert.equal(stderr,'diagnostic');
    const usage=readBuildUsage(JSON.parse(readFileSync(report,'utf8')));
    assertExit(usage.status,status,JSON.stringify(usage),f);
    assertExit(usage.waited?.exit??null,status,JSON.stringify(usage),f);
    assert.equal(usage.waited?.signal,0,JSON.stringify(usage));
    assert.ok(usage.waited&&usage.waited.user_s+usage.waited.sys_s>0,'completed child CPU is retained without liveness samples');
    assert.deepEqual(usage.args,args);assert.equal(usage.unavailable,null);assert.equal(usage.sampledAtBound,null);
    assert.equal(f.read(),null);
  }
});

test('a killed build keeps its sampled bound CPU separate from unavailable final rusage',async t=>{
  const f=frame(t),directory=join(f.path,'..'),report=join(directory,'killed.json');
  const run=observed([],{status:null,signal:'SIGKILL',timeout:'linker own CPU reached 604.130 s',sampledAtBound:{pid:71,cpu_s:604.13}});
  await expectCaseExit(f,CASE_TIMEOUT_EXIT,bound({eachProcessCpuSeconds:600,usage:{observer:{directory,binary:'private-observer'},report}}),run);
  assert.equal(f.read(),null);
  const usage=readBuildUsage(JSON.parse(readFileSync(report,'utf8')));
  assert.equal(usage.waited,null);assert.match(usage.unavailable!,/before final waited rusage/);
  assert.deepEqual(usage.sampledAtBound,{pid:71,cpu_s:604.13});assert.match(usage.reason!,/604\.130/);
});

test('successful builds refuse missing or malformed waited accounting instead of inventing zero',async t=>{
  const f=frame(t),directory=join(f.path,'..'),report=join(directory,'invalid.json');
  for(const body of [undefined,'{}']){
    if(body!==undefined)writeFileSync(report+'.child',body);
    await expectCaseExit(f,CASE_UNMEASURED_EXIT,bound({eachProcessCpuSeconds:600,usage:{observer:{directory,binary:'private-observer'},report}}),observed([]));
    assert.equal(f.read()?.kind,'tooling-setup');assert.equal(existsSync(report),false);
  }
});
