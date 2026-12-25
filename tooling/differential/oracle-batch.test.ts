import {declareOwnMembers} from '../gate/test-cgroup-members.ts';
import {testEnvironmentHandoff,fixtureEnvironment} from "../gate/test-environment.ts";
import assert from 'node:assert/strict';
import {spawn} from 'node:child_process';
import {existsSync,mkdirSync,readFileSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {test} from 'node:test';
import {spawnTest,waitFor} from '../gate/test-wait.ts';
import {testScratch} from '../gate/test-scratch.ts';
import {copyModuleClosure} from '../gate/module-closure-fixture.ts';
import {removable} from '../gate/run-temporary.ts';
import {gateEnvironment,oracleStepEnvironment,sealOracleRun} from '../gate/canonical-environment.ts';
import {hostEnvironment} from '../gate/host-environment.ts';
import {admitJob,type JobAdmission} from '../gate/job-admission.ts';
import {lineView} from '../gate/live-admission.ts';
import {ownMemory,ownMemoryEnv,withoutHanded} from '../gate/test-memory.ts';
import {oracleWorkspaceFixture} from './oracle-workspace-fixture.ts';
import {dependencyCache} from '../inputs/dependency-inputs.ts';

for(const mode of ['virtual','timeout','memory-cap','runaway','pressure'] as const){
  test(`finite oracle preparation records ${mode} at the compiler boundary`,t=>{
    const root=testScratch(t,'oracle-compile-bound'),script=join(root,'control.mjs');
    const active=new URL('../gate/active-command.ts',import.meta.url).href;
    const emit=new URL('./oracle-emit.ts',import.meta.url).href;
    const batch=new URL('./oracle-batch.ts',import.meta.url).href;
    writeFileSync(script,`
import assert from 'node:assert/strict';
import {mock} from 'node:test';
import {readFileSync,mkdirSync,existsSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
const root=${JSON.stringify(root)},mode=${JSON.stringify(mode)};
import {scriptedCommand,commandSample} from ${JSON.stringify(new URL('../gate/command-observations-fixture.ts',import.meta.url).href)};
const real=await import(${JSON.stringify(active)});
const calls=[];
mock.module(${JSON.stringify(active)},{namedExports:{...real,activeCommand:async(command,args,options)=>{
  calls.push({command,args,options});
  if(calls.length===1&&(mode==='timeout'||mode==='runaway')){
    // This consumer receives a supplied bounded-entry observation. The live
    // scope-entry control below runs the real command for the other modes.
    const entry=args.indexOf('nts-resident-worker');assert.ok(entry>=0);
    writeFileSync(args[entry+1],'supplied bounded entry');
    return scriptedCommand(command,
      mode==='timeout'?{...options,eachProcessCpuSeconds:0.2}:{...options,eachProcessCpuSeconds:undefined,cpuBudgetSeconds:0.2},
      [commandSample(300,{cpu:20,busy:true,processOwn:{pid:71,cpu:20}})]);
  }
  return real.activeCommand(command,args,options);
}}});
class OracleWorker{
  identity={fixture:true};
  async prepareBatch([request],run){
    mkdirSync(request.directory,{recursive:true});
    const python=request.entry.endsWith('next.ts')?'print("following case ran")':mode==='virtual'
      ?'import mmap; reservation=mmap.mmap(-1,8*1024**3); print("reserved",len(reservation))'
      :mode==='memory-cap'||mode==='pressure'
      ?'x=bytearray(512*1024**2); print(len(x))'
      :'while True: pass';
    const source='import subprocess,sys; r=subprocess.run([sys.executable,"-c",'+JSON.stringify(python)+']); sys.exit(r.returncode)';
    const result=await run('python3',['-c',source],root);
    if(result.status!==0)throw Error('fixture compiler failed: '+result.stderr);
    return [{manifest:join(request.directory,'manifest.json')}];
  }
  close(){}
}
mock.module(${JSON.stringify(emit)},{namedExports:{...await import(${JSON.stringify(emit)}),OracleWorker,TypeScriptDiagnosticError:class extends Error{}}});
const {prepareOracles,preparedOracle}=await import(${JSON.stringify(batch)});
const {CaseBudgetError,PressureError,publishPressure}=await import(${JSON.stringify(new URL('../gate/step-result.ts',import.meta.url).href)});
const {admitJob,recordJobPeak}=await import(${JSON.stringify(new URL('../gate/job-admission.ts',import.meta.url).href)});
const {hostObservations}=await import(${JSON.stringify(new URL('../gate/host-observations.ts',import.meta.url).href)});
const {lineStatus}=await import(${JSON.stringify(new URL('../gate/admit.ts',import.meta.url).href)});
const budget=mode==='timeout'||mode==='memory-cap';
const requests=[{key:'case',options:{entry:join(root,'input.ts'),directory:join(root,'emit')}}];
if(budget)requests.push({key:'next',options:{entry:join(root,'next.ts'),directory:join(root,'following')}});
const env=${testEnvironmentHandoff(["NTS_MACHINE_JOB","NTS_GATE_STEP","NTS_GATE_STEP_ATTEMPT","NTS_GATE_STEP_RESULT","NTS_GATE_STEP_MEMORY_BYTES"])};
const prepare=()=>prepareOracles(requests,{
  directory:join(root,'preparation'),toolchain:root,workers:1,env,memoryBytes:mode==='memory-cap'?128*2**20:2*2**30});
if(mode==='pressure'){
  assert.equal(recordJobPeak('oracle-preparation',6*2**30,env,hostObservations(env)),undefined);
  const outer=await admitJob({key:'oracle-batch-parent',what:'oracle batch parent'},{env});
  try{
    await assert.rejects(prepare(),error=>{
      assert.ok(error instanceof PressureError,String(error));
      assert.match(error.message,/aggregate reservation is smaller/);
      publishPressure(error);return true;
    });
    const [remaining]=lineStatus(env).started;
    assert.equal(remaining.id,outer.id);
    assert.equal(remaining.nested_excess_bytes,0);
  }finally{outer.release();await outer.closed;}
  const verdict=JSON.parse(readFileSync(process.env.NTS_GATE_STEP_RESULT));
  assert.equal(verdict.kind,'memory-pressure');assert.equal(verdict.verdict,'INSTRUMENT');
  assert.equal(existsSync(join(root,'preparation/members.json')),false,'pressure publishes no case row');
  assert.equal(calls.length,1);
}else{
const result=await prepare();
const member=result.case;
if(mode==='virtual')assert.ok(member.prepared,JSON.stringify(member));
else if(mode==='memory-cap')assert.match(member.memoryCap??'',/memory.cap|resident|budget/i);
else if(mode==='timeout')assert.match(member.timeout??'',/CPU bound/);
else assert.match(member.instrument??'',/runaway.*CPU/);
const finished=JSON.parse(readFileSync(join(root,'preparation/request-0/finished.json')));
assert.equal(finished.status,mode==='virtual'?'complete':mode==='runaway'?'instrument':mode);
assert.equal(calls.length,budget?2:1);
if(budget){
  assert.ok(result.next.prepared,'a bounded failure does not stop the following case');
  assert.equal(existsSync(process.env.NTS_GATE_STEP_RESULT),false,'budget exhaustion publishes no instrument hold');
  assert.throws(()=>preparedOracle(member,'consumer'),error=>{
    assert.ok(error instanceof CaseBudgetError);publishPressure(error);return true;
  });
  const verdict=JSON.parse(readFileSync(process.env.NTS_GATE_STEP_RESULT));
  assert.equal(verdict.kind,'case-budget');assert.equal(verdict.verdict,'FAIL');
}

assert.equal(calls[0].options.eachProcessCpuSeconds,real.COMPILE_CPU_BOUND_SECONDS);
assert.equal(calls[0].options.cpuBudgetSeconds,undefined,'the generic runaway budget stays at its default');
assert.ok(!calls[0].args.some(arg=>String(arg).startsWith('--as=')),'virtual space is not resident memory');
}
`);
    const run=spawnTest(process.execPath,['--experimental-test-module-mocks',script],{
      encoding:'utf8',env:ownMemoryEnv(join(root,'memory'),{...fixtureEnvironment(t),...(mode==='pressure'?{NTS_GATE_STEP_MEMORY_BYTES:String(128*2**20)}:{}),NTS_GATE_TOKEN_HELD:undefined,NTS_GATE_STEP:'oracle-control',NTS_GATE_STEP_ATTEMPT:'control',NTS_GATE_STEP_RESULT:join(root,'result.json')}),cwd:root,
    },`oracle ${mode} compiler control`);
    assert.equal(run.status,0,run.stdout+run.stderr);
    if(mode==='virtual')assert.match(readFileSync(join(root,'preparation/request-0/project-0/stdout'),'utf8'),/reserved 8589934592/);
  });
}

test('preparation inside a job asks for nothing whatever the host reads; alone, it waits its turn in the line and starts no compiler first',async t=>{
  const root=testScratch(t,'oracle-step-admission'),tree=join(root,'tree'),run=join(root,'run'),home=join(root,'home');
  let held:JobAdmission|undefined;
  try{
    mkdirSync(tree);mkdirSync(home);
    copyModuleClosure(['tooling/gate/canonical-environment.ts'],tree);
    const {cache}=oracleWorkspaceFixture(t,tree,{mode:'private',coldInstall:true});
    // The test's own line and reading: room for the step's start, and then
    // none of the machine's memory available at all.
    const memoryDirectory=join(root,'memory'),ample={availableKiB:64_000_000,totalKiB:64_000_000},memory=ownMemory(memoryDirectory,ample);
    declareOwnMembers(memory,[process.pid]);
    const launcher={...hostEnvironment(process.env),HOME:home};
    assert.throws(()=>gateEnvironment({...launcher,...cache.owned},{run,standalone:true}),/NTS_FIXTURE_DEPENDENCY_CACHE must come from owned fixture values/);
    const prepared=gateEnvironment(launcher,{run,oracleRoot:tree,oracleAdmissionContext:'gate',owned:{...memory,...cache.owned}});
    assert.equal(dependencyCache(tree,prepared.env),cache.path);
    assert.throws(()=>dependencyCache(tree,fixtureEnvironment(t)),/NTS_FIXTURE_DEPENDENCY_CACHE is missing for checkout/);
    assert.throws(()=>dependencyCache(root,prepared.env),/NTS_FIXTURE_DEPENDENCY_CACHE belongs to .*; requested checkout/);
    const planned=await sealOracleRun(prepared);
    const step=withoutHanded(oracleStepEnvironment(planned.env,'tests',true));
    // A started job standing for a gate step, which counts this test's children.
    held=await admitJob({key:'tests-step',what:'tests step'},{env:{...step},report:()=>{}});
    ownMemory(memoryDirectory,{...ample,availableKiB:0});
    const script=join(root,'preparation.mjs'),emit=new URL('./oracle-emit.ts',import.meta.url).href;
    writeFileSync(script,`
import assert from 'node:assert/strict';
import {mock} from 'node:test';
import {mkdirSync,readFileSync} from 'node:fs';
import {join} from 'node:path';
const root=${JSON.stringify(root)},mode=process.argv[2];let commands=0;
const real=await import(${JSON.stringify(emit)});
class OracleWorker{
  identity={fixture:true};
  async prepareBatch([request],run){
    commands++;mkdirSync(request.directory,{recursive:true});
    const result=await run(process.execPath,['-e','console.log("admitted compiler")'],root);
    assert.equal(result.status,0,result.stderr);
    return [{manifest:join(request.directory,'manifest.json')}];
  }
  close(){}
}
mock.module(${JSON.stringify(emit)},{namedExports:{...real,OracleWorker}});
const {prepareOracles,ORACLE_COMPILE_MEMORY_BYTES}=await import(${JSON.stringify(new URL('./oracle-batch.ts',import.meta.url).href)});
const {closeMemoryRun}=await import(${JSON.stringify(new URL('../census/worker-memory.ts',import.meta.url).href)});
try{
  const members=await prepareOracles(['one','two'].map(key=>({key,options:{entry:join(root,key+'.ts'),directory:join(root,mode,key)}})),{
    directory:join(root,mode,'preparation'),toolchain:root,workers:1,env:${testEnvironmentHandoff(["NTS_MACHINE_JOB","NTS_GATE_STEP","NTS_GATE_STEP_ATTEMPT","NTS_GATE_STEP_RESULT","NTS_GATE_STEP_MEMORY_BYTES"])}});
  assert.ok(members.one.prepared);assert.ok(members.two.prepared);assert.equal(commands,2);
  for(const ordinal of [0,1]){
    const path=join(root,mode,'preparation','request-'+ordinal,'project-0');
    const command=JSON.parse(readFileSync(join(path,'command.json'),'utf8'));
    assert.equal(command.residentLimitBytes,ORACLE_COMPILE_MEMORY_BYTES);
    assert.ok(command.args.some(arg=>arg.startsWith('--slice=')),'preparation keeps its owned resident scope');
    assert.match(readFileSync(join(path,'stdout'),'utf8'),/admitted compiler/);
  }
}finally{closeMemoryRun();}
`);
    const env:NodeJS.ProcessEnv={...step,NTS_GATE_STEP:'tests',NTS_GATE_STEP_MEMORY_BYTES:String(8*2**30)};
    // Inside the step's job: nothing is asked, though nothing is available.
    const inside=spawnTest(process.execPath,['--experimental-test-module-mocks',script,'inside'],{cwd:tree,env:{...env,...held.env},encoding:'utf8'},'oracle preparation inside a job');
    assert.equal(inside.status,0,inside.stdout+inside.stderr);
    assert.doesNotMatch(inside.stderr,/memory: /);
    assert.deepEqual(lineView(memory.NTS_MEMORY_LEDGER).started.map(entry=>entry.id),[held.id],'the preparation ran in the step\'s job and registered none');
    // Alone: it waits its turn in the line before any compiler starts.
    const alone=spawn(process.execPath,['--experimental-test-module-mocks',script,'alone'],{cwd:tree,env,stdio:['ignore','pipe','pipe']});
    let output='',stderr='';
    alone.stdout.on('data',bytes=>{output+=bytes;});alone.stderr.on('data',bytes=>{stderr+=bytes;output+=bytes;});
    const closed=new Promise<number|null>((resolve,reject)=>{alone.once('error',reject);alone.once('close',resolve);});
    try{
      // Every blocked decision is reported. Registering a ticket only records arrival order.
      const waitReport=/^memory: oracle preparation of 2 program\(s\) waits \(agent\): .*\n/m;
      await waitFor('the preparation to report its wait',()=>waitReport.test(stderr),{
        stopped:()=>alone.exitCode!==null||alone.signalCode!==null?'the preparation process exited':undefined,
      }).catch(error=>{
        throw new Error(`${String(error)}\nChild exit code: ${alone.exitCode}, signal: ${alone.signalCode}\n${output}`,{cause:error});
      });
      assert.equal(lineView(memory.NTS_MEMORY_LEDGER).waiting.find(entry=>entry.what==='oracle preparation of 2 program(s)')?.rank,'agent');
      assert.equal(existsSync(join(root,'alone','preparation','request-0')),false,'no compiler starts before its start');
      ownMemory(memoryDirectory,ample);
      assert.equal(await closed,0,output);
    }finally{if(alone.exitCode===null)alone.kill();await closed;}
    assert.deepEqual(lineView(memory.NTS_MEMORY_LEDGER).started.map(entry=>entry.id),[held.id],'its own start ended with it');
  }finally{if(held){held.release();await held.closed;}removable(root);}
});
