import {scriptedCommand,commandSample} from '../gate/command-observations-fixture.ts';
import {publishHung} from '../gate/step-result.ts';
import type {compileActive} from '../census/worker-memory.ts';
import {testEnvironment,fixtureEnvironment,testEnvironmentHandoff} from "../gate/test-environment.ts";
import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {existsSync,readFileSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {after,test} from 'node:test';
import {closeMemoryRun,MemoryWorker,type MemoryScope} from '../census/worker-memory.ts';
import {COMMAND_IDLE_GUARD_MS,COMPILE_CPU_BOUND_SECONDS,CommandNotMeasuredError} from '../gate/active-command.ts';
import {ToolingInstrumentError,readStepInstrument} from '../gate/step-result.ts';
import {testScratch} from '../gate/test-scratch.ts';
import {ownMemory} from '../gate/test-memory.ts';
import {spawnTest} from '../gate/test-wait.ts';
import {ORACLE_HEAP_FLAGS,ORACLE_PLANNER_LIMITS,oracleChildProblem,oracleExecutionLimits,oracleNode,runOracleCommand,runOraclePlanner,v8HeapStop} from './oracle-execution.ts';
import {ORACLE_EXECUTION_POLICY as policy} from './oracle-execution-policy.ts';
import {OracleRunFailure,runOracleArm} from './record-oracles.ts';

after(closeMemoryRun);
const unAttributedAnswer=/a scope member was killed by the resident cap while the leader exited on its own; the oracle answer cannot be attributed/;
test('the recorder and native launcher share the stated population policy',()=>{
  assert.deepEqual(oracleExecutionLimits('benchmarks/cases/subject/case.ts'),{cpuSeconds:60,residentBytes:2*2**30});
  assert.deepEqual(oracleExecutionLimits('tests/programs/subject/main.ts'),{cpuSeconds:15,residentBytes:2*2**30});
});
test('virtual reservation alone does not exhaust the oracle resident scope',async t=>{
  const source=`const m=new WebAssembly.Memory({initial:1,maximum:65536}); const fs=await import('node:fs'); console.log(fs.readFileSync('/proc/self/status','utf8').match(/^VmSize:\\s+(\\d+)/m)[1]); console.log(m.buffer.byteLength);`;
  const result=await runOracleCommand(process.execPath,[...ORACLE_HEAP_FLAGS,'--input-type=module','-e',source],{source:'benchmarks/cases/private/case.ts',env:fixtureEnvironment(t,ownMemory(testScratch(t,'oracle-virtual'),{resident:{kind:'live'}}))});
  assert.equal(result.run.status,0,result.run.stderr);assert.equal(result.budget,undefined);
  assert.ok(Number(result.run.stdout.split('\n')[0])*1024>2*2**30,'more than 2 GiB is reserved virtually');
  assert.ok(result.residentPeakBytes<2*2**30);
});
test('only an observed CPU or own resident bound is a case budget',async t=>{
  const root=testScratch(t,'oracle-timeout'),script=join(root,'control.ts');
  writeFileSync(script,`
import {mock} from 'node:test';
import {writeFileSync} from 'node:fs';
import {scriptedCommand,commandSample} from ${JSON.stringify(new URL('../gate/command-observations-fixture.ts',import.meta.url).href)};
const activeURL=${JSON.stringify(new URL('../gate/active-command.ts',import.meta.url).href)},real=await import(activeURL);
let arm;
mock.module(activeURL,{namedExports:{...real,activeCommand:async(command,args,options)=>{
  const entry=args.indexOf('nts-resident-worker');if(entry<0)throw Error('no supplied scope entry');
  writeFileSync(args[entry+1],'supplied bounded entry');
  const samples=arm.cpu?[commandSample(300,{cpu:10,processOwn:{pid:71,cpu:10}})]:[];
  return scriptedCommand(command,options,samples,{status:arm.status,signal:arm.signal,stdoutRaw:Buffer.alloc(0),stderrRaw:Buffer.alloc(0)});
}}});
const {runOracleCommand,ORACLE_HEAP_FLAGS}=await import(${JSON.stringify(new URL('./oracle-execution.ts',import.meta.url).href)});
const {closeMemoryRun,MemoryWorker}=await import(${JSON.stringify(new URL('../census/worker-memory.ts',import.meta.url).href)});
const {testEnvironment}=await import(${JSON.stringify(new URL('../gate/test-environment.ts',import.meta.url).href)});
const resident={status:null,signal:'SIGKILL',oom:1,kills:1};
const descendant={...resident,status:0,signal:null};
const controls={
  cpu:{status:null,signal:'SIGKILL',cpu:true,oom:0,kills:0},
  resident,
  allocationFailure:{...resident,kills:0},
  encodedExit:{...resident,status:137,signal:null},
  cpuWithResidentEvents:{...resident,cpu:true},
  otherSignal:{...resident,signal:'SIGABRT'},
  descendant,
  completed:{...descendant,oom:0,kills:0},
};
try{
  const outcomes={};
  for(const [name,value] of Object.entries(controls)){
    arm=value;
    let reads=0;
    const counters=mock.method(MemoryWorker.prototype,'counters',()=>reads++===0?{oom:0,kills:0}:{oom:arm.oom,kills:arm.kills});
    try{
      outcomes[name]=await runOracleCommand(process.execPath,[...ORACLE_HEAP_FLAGS,'-e','process.exit(127)'],
        {source:'private',env:testEnvironment(),limits:{cpuSeconds:0.1,residentBytes:2*2**30}});
    }catch(error){
      outcomes[name]={error:{kind:error.kind,reason:error.message}};
    }finally{counters.mock.restore();}
  }
  process.stdout.write(JSON.stringify(outcomes));
}finally{await closeMemoryRun();}
`);
  const control=spawnTest(process.execPath,['--experimental-test-module-mocks',script],{encoding:'utf8',env:fixtureEnvironment(t)},'supplied oracle CPU boundary');
  assert.equal(control.status,0,control.stdout+control.stderr);
  const {cpu,resident,allocationFailure,encodedExit,cpuWithResidentEvents,otherSignal,descendant,completed}=JSON.parse(control.stdout);
  assert.equal(cpu.budget?.outcome,'timeout');assert.equal(cpu.budget?.bound,0.1);
  assert.equal(resident.budget?.outcome,'memory-cap');
  assert.equal(allocationFailure.budget,undefined,'an OOM event with no kill is insufficient');
  assert.equal(cpuWithResidentEvents.budget?.outcome,'timeout','a confirmed supervisor stop has its own cause');
  assert.match(cpuWithResidentEvents.budget?.reason,/the resident scope also recorded an OOM kill/);
  for(const outcome of [encodedExit,otherSignal,descendant]){
    assert.equal(outcome.error?.kind,'tooling-cleanup');
    assert.match(outcome.error?.reason,unAttributedAnswer);
  }
  assert.equal(completed.run.status,0);assert.equal(completed.budget,undefined,'the same exit with unchanged counters is the program’s answer');
  const capped=await runOracleCommand(process.execPath,[...ORACLE_HEAP_FLAGS,'-e','const held=[];for(;;)held.push(Buffer.alloc(16*1024*1024,1));'],{source:'private',env:fixtureEnvironment(t,ownMemory(join(root,'resident'),{resident:{kind:'live'}})),limits:{cpuSeconds:15,residentBytes:128*2**20}});
  assert.equal(capped.budget?.outcome,'memory-cap');assert.equal(capped.budget?.bound,128*2**20);
  const stopped=await runOracleCommand(process.execPath,[...ORACLE_HEAP_FLAGS,'-e',"process.kill(process.pid,'SIGKILL')"],{source:'private',env:testEnvironment()});
  assert.equal(stopped.run.signal,'SIGKILL');
  assert.equal(stopped.budget,undefined,'an unproven signal is never a resident hit');
});

const residentAllocation='const held=[];for(let i=0;i<32;i++)held.push(Buffer.alloc(16*2**20,1));';
const residentHelper=`
const {existsSync,watch,writeFileSync}=require('node:fs');
const [root,ready,release,allocates]=process.argv.slice(1);
const observer=watch(root,()=>{
  if(!existsSync(release))return;
  observer.close();
  if(allocates==='yes'){${residentAllocation}}
});
writeFileSync(ready,String(process.pid));
process.send('ready');`;
const residentOracle=`
const {existsSync,watch,writeSync}=require('node:fs');
const [root,ready,release,allocates,leaderRelease,leaderSignal]=process.argv.slice(1);
const child=require('node:child_process').spawn(process.execPath,['-e',${JSON.stringify(residentHelper)},root,ready,release,allocates],
  {detached:true,stdio:['ignore','ignore','ignore','ipc']});
child.once('message',()=>{
  child.disconnect();
  if(leaderRelease){
    watch(root,()=>{if(existsSync(leaderRelease))process.exit(0);});
  }
  writeSync(1,'oracle answer');
  if(leaderSignal)process.kill(process.pid,leaderSignal);
  if(!leaderRelease)process.exit(0);
});`;
const releaseResidentHelper=`
import {writeFileSync} from 'node:fs';
import {waitFor} from ${JSON.stringify(new URL('../gate/test-wait.ts',import.meta.url).href)};
import {readProcessStat} from ${JSON.stringify(new URL('./process-stat/main.ts',import.meta.url).href)};
const [file,pid,leaderRelease,leader]=process.argv.slice(1);
if(leaderRelease){
  if(!readProcessStat(Number(leader))?.live)throw Error('oracle leader exited before its release');
  writeFileSync(leaderRelease,'release');
  await waitFor('the leader to become a kernel zombie',()=>readProcessStat(Number(leader))?.state==='Z');
}
if(!readProcessStat(Number(pid))?.live)throw Error('oracle helper exited before its cleanup release');
writeFileSync(file,'release');
await waitFor('the detached oracle helper to exit',()=>!readProcessStat(Number(pid))?.live);`;

for(const leaderSignal of ['', 'SIGKILL'])test(
  `a resident kill during scope cleanup holds the oracle after the leader's own ${leaderSignal||'exit code'}`,async t=>{
  const originalStop=MemoryWorker.prototype.stop;
  for(const allocates of ['yes','no']){
    const root=testScratch(t,'oracle-cleanup'),ready=join(root,'ready'),release=join(root,'release'),frame=join(root,'frame.json');
    const env=fixtureEnvironment(t,{...ownMemory(join(root,'memory'),{resident:{kind:'live'}}),
      NTS_GATE_STEP:'oracle-cleanup',NTS_GATE_STEP_ATTEMPT:allocates,NTS_GATE_STEP_RESULT:frame});
    const stop=t.mock.method(MemoryWorker.prototype,'stop',function(this:MemoryWorker,scope:MemoryScope){
      try{
        if(!existsSync(release)&&existsSync(ready)){
          assert.equal(this.counters().kills,0,'the helper has reached cleanup without a kill');
          const pid=readFileSync(ready,'utf8');
          const result=spawnTest(process.execPath,['--input-type=module','-e',releaseResidentHelper,release,pid],
            {cwd:root,env,encoding:'utf8'},'release the helper during oracle scope cleanup');
          assert.equal(result.status,0,result.stderr);
          assert.equal(this.counters().kills>0,allocates==='yes','only the allocating helper is killed');
        }
      }finally{originalStop.call(this,scope);}
    });
    try{
      const answer=runOracleArm(root,0,process.execPath,[...ORACLE_HEAP_FLAGS,'-e',residentOracle,root,ready,release,allocates,'',leaderSignal],
        {source:'private',env,limits:{cpuSeconds:15,residentBytes:128*2**20}});
      if(allocates==='yes'){
        await assert.rejects(answer,error=>error instanceof OracleRunFailure&&error.failure instanceof ToolingInstrumentError&&
          error.failure.kind==='tooling-cleanup'&&unAttributedAnswer.test(error.failure.message));
        assert.equal(existsSync(join(root,'0.execution.json')),false);
        assert.equal(existsSync(join(root,'0.stdout')),false);
        const instrument=readStepInstrument(frame,'oracle-cleanup',allocates);
        assert.equal(instrument?.kind,'tooling-cleanup');
        assert.match(instrument.reason,unAttributedAnswer);
      }else{
        if(leaderSignal)await assert.rejects(answer,error=>error instanceof OracleRunFailure&&error.failure instanceof ToolingInstrumentError&&
          error.failure.kind==='tooling-setup'&&error.failure.message.endsWith(leaderSignal));
        else assert.equal(await answer,0);
        assert.equal(readFileSync(join(root,'0.stdout'),'utf8'),'oracle answer');
        const report=JSON.parse(readFileSync(join(root,'0.execution.json'),'utf8'));
        assert.equal(report.run.signal,leaderSignal||null);
        assert.equal(report.budget,undefined);
        assert.equal(readStepInstrument(frame,'oracle-cleanup',allocates),undefined);
      }
      assert.ok(existsSync(release),'scope cleanup released the helper');
    }finally{stop.mock.restore();}
  }
});

test('resident helper kills before leader exit or while its leader is a zombie prevent an answer',t=>{
  const scratch=testScratch(t,'oracle-exit-window'),script=join(scratch,'window.mjs');
  const waitingOracle=`
const {existsSync,watch,writeSync}=require('node:fs');
const [root,leaderRelease]=process.argv.slice(1);
watch(root,()=>{if(existsSync(leaderRelease))process.exit(0);});
writeSync(1,'oracle answer');`;
  writeFileSync(script,`
import assert from 'node:assert/strict';
import {randomUUID} from 'node:crypto';
import {mock} from 'node:test';
import {readFileSync,writeFileSync} from 'node:fs';
import {basename} from 'node:path';
import {spawnTest} from ${JSON.stringify(new URL('../gate/test-wait.ts',import.meta.url).href)};
import {spawnTestUnit} from ${JSON.stringify(new URL('../gate/test-unit.ts',import.meta.url).href)};
import {readLimits} from ${JSON.stringify(new URL('../gate/scopes/memory-limits.ts',import.meta.url).href)};
import {closeMemoryRun,memoryEvents} from ${JSON.stringify(new URL('../census/worker-memory.ts',import.meta.url).href)};
import {readProcessStat} from ${JSON.stringify(new URL('./process-stat/main.ts',import.meta.url).href)};
const [root,ready,release,allocates,leaderRelease,ordering]=process.argv.slice(2);
const env=${testEnvironmentHandoff(['NTS_GATE_STEP','NTS_GATE_STEP_ATTEMPT','NTS_GATE_STEP_RESULT','NTS_GATE_STEP_MEMORY_BYTES','NTS_GATE_SCOPE_EXPECTED','NTS_MACHINE_JOB','NTS_MEMORY_PRIORITY'])};
const activeURL=${JSON.stringify(new URL('../gate/active-command.ts',import.meta.url).href)},real=await import(activeURL);
let released=false;
mock.module(activeURL,{namedExports:{...real,activeCommand(command,args,options){
  return real.activeCommand(command,args,{...options,
    observations:{...real.liveCommandObservations(options.env,options.boundedEntry),watch:()=>()=>{}},
    onActivity({pid}){
      if(released)return;
      released=true;
      const group=options.env.NTS_CENSUS_WORKER_GROUP;
      assert.ok(group);
      assert.equal(readLimits(group).max,128*2**20);
      assert.equal(memoryEvents(group).kills,0);
      if(ordering==='pre-exit'){
        // A lower cap on the helper's service lets the resident worker see
        // the kill while the oracle leader is still alive in its own scope.
        const source=allocates==='yes'?${JSON.stringify(residentAllocation)}:'';
        const helper=spawnTestUnit(['--wait','--pipe','--quiet','--collect','--unit=nts-test-oracle-helper-'+randomUUID(),
          '--slice='+basename(group),'-p','MemoryMax=64M','-p','MemorySwapMax=0','-p','OOMPolicy=kill','--',process.execPath,'-e',source],
          {cwd:root,env},'run a helper in the oracle worker while its leader waits');
        assert.equal(helper.status===0,allocates==='no',helper.stderr);
        assert.ok(readProcessStat(pid)?.live,'the leader has not exited when the helper ends');
        writeFileSync(leaderRelease,'release');
      }else{
        // The helper exits in the same supervisor turn that observes the
        // leader become a zombie, before Node can dispatch the exit event.
        const helper=readFileSync(ready,'utf8');
        const result=spawnTest(process.execPath,['--input-type=module','-e',${JSON.stringify(releaseResidentHelper)},release,helper,leaderRelease,String(pid)],
          {cwd:root,env,encoding:'utf8'},'release the helper while the exited leader is still a zombie');
        assert.equal(result.status,0,result.stderr);
      }
      assert.equal(memoryEvents(group).kills>0,allocates==='yes');
    }
  });
}}});
const {runOracleArm,OracleRunFailure}=await import(${JSON.stringify(new URL('./record-oracles.ts',import.meta.url).href)});
const {ORACLE_HEAP_FLAGS}=await import(${JSON.stringify(new URL('./oracle-execution.ts',import.meta.url).href)});
try{
  const child=ordering==='pre-exit'?[${JSON.stringify(waitingOracle)},root,leaderRelease]
    :[${JSON.stringify(residentOracle)},root,ready,release,allocates,leaderRelease];
  const status=await runOracleArm(root,0,process.execPath,[...ORACLE_HEAP_FLAGS,'-e',...child],
    {source:'private',env,limits:{cpuSeconds:15,residentBytes:(ordering==='reduced-grant'?256:128)*2**20}});
  process.stdout.write(JSON.stringify({status,released}));
}catch(error){
  const cause=error instanceof OracleRunFailure?error.failure:error;
  process.stdout.write(JSON.stringify({kind:cause.kind,name:cause.name,reason:cause.message,released}));
}finally{await closeMemoryRun();}
`);
  for(const ordering of ['pre-exit','zombie','reduced-grant'])for(const allocates of ['yes','no']){
    const root=testScratch(t,'oracle-helper'),release=join(root,'release'),frame=join(root,'frame.json');
    const env=fixtureEnvironment(t,{...ownMemory(join(root,'memory'),{resident:{kind:'live'}}),
      ...(ordering==='reduced-grant'?{NTS_GATE_STEP_MEMORY_BYTES:String(128*2**20)}:{}),
      NTS_GATE_STEP:'oracle-zombie',NTS_GATE_STEP_ATTEMPT:allocates,NTS_GATE_STEP_RESULT:frame});
    const control=spawnTest(process.execPath,['--experimental-test-module-mocks',script,root,join(root,'ready'),release,allocates,join(root,'leader'),ordering],
      {encoding:'utf8',env},'run the oracle and its post-exit helper in a real resident scope');
    assert.equal(control.status,0,control.stdout+control.stderr);
    const outcome=JSON.parse(control.stdout);
    assert.equal(outcome.released,true);
    if(allocates==='yes'){
      const instrument=readStepInstrument(frame,'oracle-zombie',allocates);
      if(ordering==='reduced-grant'){
        assert.equal(outcome.name,'PressureError',outcome.reason);
        assert.match(outcome.reason,/oracle execution not measured: resident (own-limit|aggregate-pressure)/);
        assert.equal(instrument,undefined);
      }else{
        assert.equal(outcome.kind,'tooling-cleanup',outcome.reason);
        assert.match(outcome.reason,unAttributedAnswer);
        assert.equal(instrument?.kind,'tooling-cleanup');
      }
      assert.equal(existsSync(join(root,'0.execution.json')),false);
      assert.equal(existsSync(join(root,'0.stdout')),false);
    }else{
      assert.equal(outcome.status,0,outcome.reason);
      assert.equal(readFileSync(join(root,'0.stdout'),'utf8'),'oracle answer');
      assert.equal(JSON.parse(readFileSync(join(root,'0.execution.json'),'utf8')).budget,undefined);
      assert.equal(readStepInstrument(frame,'oracle-zombie',allocates),undefined);
    }
  }
});

test("V8's own line names a stop at the heap limit, and a size limit is no heap limit",()=>{
  const reached='FATAL ERROR: Reached heap limit Allocation failed - JavaScript heap out of memory';
  const ineffective='FATAL ERROR: Ineffective mark-compacts near heap limit Allocation failed - JavaScript heap out of memory';
  assert.equal(v8HeapStop(`\n<--- Last few GCs --->\n\n[1:0x1]  6025 ms: Scavenge 1017.6 (1020.7) -> 1017.6 (1023.0) MB\n${ineffective}\n----- Native stack trace -----\n`),ineffective);
  assert.equal(v8HeapStop(reached+'\n'),reached);
  assert.equal(v8HeapStop('FATAL ERROR: invalid table size Allocation failed - JavaScript heap out of memory\n'),null);
  assert.equal(v8HeapStop('console.error said: '+reached+'\n'),null,'a line that only quotes V8 is no stop');
  assert.equal(v8HeapStop(''),null);
});
test('the node an oracle command runs is found past the wrappers that start it',()=>{
  assert.equal(oracleNode('taskset',['-c','4','/opt/node/bin/node','--import','data:x','driver.mjs']),'/opt/node/bin/node');
  assert.equal(oracleNode('taskset',['0x10','node','driver.mjs']),'node');
  assert.equal(oracleNode('prlimit',['--core=0','--cpu=2:3','node','--input-type=module','-e','x']),'node');
  assert.equal(oracleNode(process.execPath,['driver.mjs']),process.execPath);
  assert.equal(oracleNode('sh',['-c','node driver.mjs']),null);
  assert.equal(oracleNode('taskset',['-c','4','./program']),null);
});

const HEAP_LIMIT="process.stdout.write(String(require('node:v8').getHeapStatistics().heap_size_limit))";
// Large arrays reach the heap limit in a second, where small objects take several.
const FILL_HEAP='const held=[];for(;;)held.push(new Array(1<<17).fill(1.5));';
const UNSET=(()=>{const env={...testEnvironment()};delete env.NODE_OPTIONS;return env;})();
test("an oracle child's heap limit is the policy's in its scope, whatever NODE_OPTIONS it inherits",async()=>{
  for(const options of [undefined,'--max-old-space-size=8192 --max-semi-space-size=64','--max_old_space_size=8192']){
    const env=options===undefined?UNSET:{...UNSET,NODE_OPTIONS:options};
    const probe=await runOracleCommand(process.execPath,[...ORACLE_HEAP_FLAGS,'-e',HEAP_LIMIT],{source:'tests/programs/private/main.ts',env});
    assert.equal(probe.run.status,0,probe.run.stderr);
    assert.equal(Number(probe.run.stdout),policy.heapBytes,'NODE_OPTIONS '+(options??'unset'));
  }
  // The control differs in one thing: no heap flags, so node sizes the heap itself, from the scope or from NODE_OPTIONS.
  const sized=spawnSync(process.execPath,['-e',HEAP_LIMIT],{encoding:'utf8',env:{...UNSET,NODE_OPTIONS:'--max-old-space-size=8192'}});
  assert.notEqual(Number(sized.stdout),policy.heapBytes);
});
test('an oracle child is refused without the policy\'s heap flags, with another heap flag, or under the option that overrides them',async()=>{
  assert.equal(oracleChildProblem('prlimit',['--core=0','node',...ORACLE_HEAP_FLAGS,'driver.mjs'],UNSET),null);
  assert.equal(oracleChildProblem('taskset',['-c','4',process.execPath,...ORACLE_HEAP_FLAGS,'--import','data:x','driver.mjs'],{...UNSET,NODE_OPTIONS:'--max-old-space-size=8192'}),null);
  assert.match(oracleChildProblem('sh',['-c','node driver.mjs'],UNSET)!,/^an oracle child runs node, not sh -c node driver\.mjs$/);
  assert.match(oracleChildProblem(process.execPath,['driver.mjs'],UNSET)!,/heap flags \(--max-old-space-size=\d+ --max-semi-space-size=\d+\) and no other, not none$/);
  assert.match(oracleChildProblem(process.execPath,[...ORACLE_HEAP_FLAGS,'--max_old_space_size=4096','driver.mjs'],UNSET)!,/and no other, not .* --max_old_space_size=4096$/);
  assert.match(oracleChildProblem(process.execPath,[...ORACLE_HEAP_FLAGS,'--max-heap-size=4096','driver.mjs'],UNSET)!,/not .* --max-heap-size=4096$/);
  for(const options of ['--max-old-space-size-percentage=90','--no-warnings --max_old_space_size_percentage 50%'])
    assert.match(oracleChildProblem(process.execPath,[...ORACLE_HEAP_FLAGS,'driver.mjs'],{...UNSET,NODE_OPTIONS:options})!,/^NODE_OPTIONS sets --max[-_]old[-_]space[-_]size[-_]percentage(=90)?, which overrides the oracle execution policy's heap; unset it$/);
  // Refused before a scope is made: the child never runs.
  await assert.rejects(runOracleCommand(process.execPath,['-e',HEAP_LIMIT],{source:'private',env:UNSET}),
    error=>error instanceof ToolingInstrumentError&&/^oracle execution refused: an oracle child starts with/.test(error.message));
  await assert.rejects(runOracleCommand(process.execPath,[...ORACLE_HEAP_FLAGS,'-e',HEAP_LIMIT],{source:'private',env:{...UNSET,NODE_OPTIONS:'--max-old-space-size-percentage=90'}}),
    error=>error instanceof ToolingInstrumentError&&/^oracle execution refused: NODE_OPTIONS sets --max-old-space-size-percentage=90/.test(error.message));
});
test("a run V8 stops at its heap limit is held to the policy's heap, never to the resident scope it did not fill",async()=>{
  // Started as the native differential starts it, past a wrapper, in the policy's own scope.
  const stopped=await runOracleCommand('prlimit',['--core=0',process.execPath,...ORACLE_HEAP_FLAGS,'-e',FILL_HEAP],{source:'private',env:testEnvironment()});
  assert.equal(stopped.run.signal,'SIGABRT');
  assert.ok(stopped.residentPeakBytes<policy.residentBytes,'the resident scope was never full');
  assert.ok(stopped.budget,'no budget: '+stopped.run.stderr);
  const {reason,...budget}=stopped.budget;
  assert.deepEqual(budget,{phase:'execute',outcome:'memory-cap',bound:policy.heapBytes,signal:'SIGABRT'});
  assert.match(reason,new RegExp(`^oracle memory-cap: private stopped at V8's ${policy.heapBytes} byte JavaScript heap limit, the oracle execution policy's: FATAL ERROR: .*heap limit.* - JavaScript heap out of memory$`));
  // The control differs in one thing: a scope smaller than the heap, so the kernel stops the run at the resident bound first.
  const capped=await runOracleCommand(process.execPath,[...ORACLE_HEAP_FLAGS,'-e',FILL_HEAP],{source:'private',env:testEnvironment(),limits:{cpuSeconds:15,residentBytes:512*2**20}});
  assert.equal(capped.budget?.outcome,'memory-cap');assert.equal(capped.budget?.bound,512*2**20);
});

test('an oracle child uses no compile cache, and its caller\'s environment does not change',async()=>{
  const env:NodeJS.ProcessEnv={...testEnvironment(),NODE_COMPILE_CACHE:'/one/shared/cache'};delete env.NODE_DISABLE_COMPILE_CACHE;
  const before={...env},value=await runOracleCommand(process.execPath,[...ORACLE_HEAP_FLAGS,'-p','String(process.env.NODE_DISABLE_COMPILE_CACHE)+require("node:module").getCompileCacheDir()'],{source:'tests/programs/private/main.ts',env});
  assert.equal(Buffer.from(value.stdoutHex,'hex').toString(),'1undefined\n');
  assert.deepEqual(env,before);
});

test('the shared execution transports stdout and stderr byte for byte',async()=>{
  const value=await runOracleCommand(process.execPath,[...ORACLE_HEAP_FLAGS,'-e','process.stdout.write(Buffer.from([0,255,128]));process.stderr.write(Buffer.from([254,0]));'],{source:'tests/programs/private/main.ts',env:testEnvironment()});
  assert.equal(value.run.status,0);assert.equal(value.stdoutHex,'00ff80');assert.equal(value.stderrHex,'fe00');
});

// A planner fixture receives the planner's arguments. Its step frame is the
// test's own, so a hold it publishes is read here and reaches no gate step.
function planner(t:{after(fn:()=>void):void},interpreter:string,body:string){
  const root=testScratch(t,'oracle-planner'),file=join(root,'oracle-plan'),result=join(root,'result.json');
  writeFileSync(file,`#!${interpreter}\n${body}\n`,{mode:0o755});
  return {file,env:{...fixtureEnvironment(t),NTS_GATE_STEP_RESULT:result,NTS_GATE_STEP:'oracle-planner-control',NTS_GATE_STEP_ATTEMPT:'control'},
    published:()=>existsSync(result)?(JSON.parse(readFileSync(result,'utf8')) as {kind:string}).kind:null};
}
test('the planner is held as a case compile is: its CPU bound, and the shared activity guard',()=>{
  assert.deepEqual(ORACLE_PLANNER_LIMITS,{cpuSeconds:COMPILE_CPU_BOUND_SECONDS,idleMs:COMMAND_IDLE_GUARD_MS});
});
// What oracle-plan prints first, once its capture finds its entry.
const ENTRY={entry:'/fixtures/benchmarks/cases/slow/case.ts',source:'benchmarks/cases/slow/case.ts'};
const suppliedPlanner=(samples:Parameters<typeof scriptedCommand>[2],stdout=''):typeof compileActive=>async(_tools,command,_args,options={})=>{
  const result=scriptedCommand(command,options,samples,{stdout});
  if(result.hung){publishHung(result.hung,options.env);throw new CommandNotMeasuredError(result);}
  return {...result,memoryKilled:false,residentLimitBytes:2*2**30,residentRunBytes:2*2**30};
};
test('a planner past its CPU bound planned no population: a plan budget, which is no hold',async t=>{
  const f=planner(t,process.execPath,'process.exit(127)');
  const planned=await runOraclePlanner(f.file,['project.json'],{env:f.env,limits:{cpuSeconds:0.3,idleMs:2000},compile:suppliedPlanner([commandSample(300,{cpu:30,processOwn:{pid:71,cpu:30}})])});
  assert.ok('budget' in planned,JSON.stringify(planned));
  const {reason,...budget}=planned.budget;
  assert.deepEqual(budget,{phase:'plan',outcome:'timeout',bound:0.3,signal:'SIGKILL'});
  assert.match(reason,/^oracle planner timed out: .* used its 0\.3 s CPU bound: process \d+ own CPU reached/);
  assert.equal(planned.entry,undefined,'it named no entry before its bound');
  assert.equal(f.published(),null,'a budget is the case outcome, never the step hold');
});
test('a plan budget is for the entry its planner named before its bound',async t=>{
  const f=planner(t,process.execPath,'process.exit(127)');
  const planned=await runOraclePlanner(f.file,['project.json'],{env:f.env,limits:{cpuSeconds:0.3,idleMs:2000},compile:suppliedPlanner([commandSample(300,{cpu:30,processOwn:{pid:71,cpu:30}})],JSON.stringify(ENTRY)+'\n')});
  assert.ok('budget' in planned,JSON.stringify(planned));
  assert.deepEqual(planned.entry,ENTRY);
  assert.equal(f.published(),null);
});
test('an active planner that prints nothing until it is done is not stopped by the activity bound',async t=>{
  // Busy activity remains live even after an arbitrary virtual scheduling delay.
  const f=planner(t,process.execPath,'process.exit(127)');
  const planned=await runOraclePlanner(f.file,['project.json'],{env:f.env,limits:{cpuSeconds:60,idleMs:1000},compile:suppliedPlanner([commandSample(9_000_000,{busy:true})],JSON.stringify(ENTRY)+'\n'+JSON.stringify({planned:'project.json'})+'\n')});
  assert.deepEqual(planned,{plan:'{"planned":"project.json"}\n',entry:ENTRY},'the plan is the rest, byte for byte');
  assert.equal(f.published(),null);
});
test('a planner that names no entry first is held, never read as a plan',async t=>{
  for(const body of ['process.stdout.write(JSON.stringify({planned:true})+"\\n");','process.stdout.write(\'{"entry":"relative.ts","source":null}\\n{}\\n\');','process.stdout.write("{}");']){
    const f=planner(t,process.execPath,body);
    await assert.rejects(runOraclePlanner(f.file,['project.json'],{env:f.env,limits:{cpuSeconds:60,idleMs:60_000}}),
      error=>error instanceof ToolingInstrumentError&&/^oracle planner held: (its first line names no entry|it named no entry)/.test(error.message),body);
  }
});
test('a planner with no output, CPU or busy thread measured nothing: hung, held, never a budget',async t=>{
  const f=planner(t,process.execPath,'process.exit(127)');
  await assert.rejects(runOraclePlanner(f.file,['project.json'],{env:f.env,limits:{cpuSeconds:60,idleMs:1000},compile:suppliedPlanner([commandSample(1000)])}),
    error=>error instanceof CommandNotMeasuredError&&error.kind==='hung');
  assert.equal(f.published(),'hung');
});
test('a planner that fails is held with its diagnostic, never a budget',async t=>{
  const f=planner(t,'/bin/sh','echo "the program does not typecheck" >&2; exit 3');
  await assert.rejects(runOraclePlanner(f.file,['project.json'],{env:f.env,limits:{cpuSeconds:60,idleMs:60_000}}),
    error=>error instanceof ToolingInstrumentError&&/^oracle planner held: exit 3\n.*does not typecheck/s.test(error.message));
});
