// The live ledger scheduling and shutdown controls are removed with #1147.
import assert from 'node:assert/strict';
import {test} from 'node:test';
import {existsSync,mkdirSync,readFileSync,readdirSync,rmSync,symlinkSync,writeFileSync} from 'node:fs';
import {spawn} from 'node:child_process';
import {dirname,join} from 'node:path';
import {gateEnvironment} from './canonical-environment.ts';
import {gateFixtureMemory,writeGateFixtureScript} from './fixed-members-fixture.ts';
import {declareOwnMembers,fixedMembersUnitCommand} from './test-cgroup-members.ts';
import {testEnvironmentHandoff,fixtureEnvironment} from './test-environment.ts';
import {removable} from './run-temporary.ts';
import {copyModuleClosure} from './module-closure-fixture.ts';
import {oracleWorkspaceFixture} from '../differential/oracle-workspace-fixture.ts';
import {spawnTest,waitFor} from './test-wait.ts';
import {newTestScratch} from './test-scratch.ts';
import {fixtureToolingSlice} from './tooling-slice-fixture.ts';
import {hostObservations} from './host-observations.ts';
import {ownMemory} from './test-memory.ts';
import {historyFile,writeCostHistory} from './step-scheduling.ts';
import {readLedger,reserve} from './memory-ledger.ts';

// A gate environment prunes its HOME's registry of closed run temporaries, an
// evictable cache: these fixtures own theirs, so the account's is never touched.
function fixture(t:{after(fn:()=>void):void}) {
  const run=newTestScratch("canonical-environment-run");t.after(()=>{removable(run);rmSync(run,{recursive:true,force:true});});
  return {run,base:{PATH:process.env.PATH,HOME:join(run,"home"),XDG_RUNTIME_DIR:process.env.XDG_RUNTIME_DIR,DBUS_SESSION_BUS_ADDRESS:process.env.DBUS_SESSION_BUS_ADDRESS,JAVA_HOME:"/jdk with spaces",CARGO_HOME:"/cargo",RUSTUP_HOME:"/rustup"}};
}

/**
 * A gate runner started at its test's startup arm: its tree copied, its one
 * step a stand-in, a memory reading of `availableKiB` and a ledger of its own,
 * in a unit of its own inside a slice of its own -- stopped with that slice,
 * and with this test, however the test itself ends. The runner gets that
 * slice as its tooling slice, so every slice it starts nests there at this
 * test's rank: its own `NTS_MEMORY_PRIORITY` orders only its private ledger,
 * never the machine's CPU.
 */
function startupRunner(t:{after(fn:()=>void):void},availableKiB:number,oracle?:"priority"|"lost"){
  const {run,base}=fixture(t),root=join(run,'repo'),gate=join(root,'tooling/gate');
  mkdirSync(gate,{recursive:true});
  const source=new URL('./',import.meta.url).pathname;
  const looked=join(run,'schedule-looked');
  copyModuleClosure(['tooling/gate/run.mjs'],root);
  const {cache}=oracleWorkspaceFixture(t,root,{mode:'private',coldInstall:true});
  if(oracle==='priority'){
    const target=join(root,'tooling/gate/run.mjs');
      const text=readFileSync(target,'utf8'),callback='outrankedLook = null; schedule();';
      assert.ok(text.includes(callback));
      // Observe the real priority timer reaching schedule, while capture waits.
      writeFileSync(target,text.replace(callback,callback+` writeFileSync(${JSON.stringify(looked)}, "looked");`));
  }
  symlinkSync(join(source,'times.tsv'),join(gate,'times.tsv'));
  const listed=spawnTest('sh',[join(source,'all.sh'),'--list'],{encoding:'utf8'});
  assert.equal(listed.status,0,listed.stderr);
  writeGateFixtureScript(join(gate,'all.sh'),`#!/bin/sh
if [ "$1" = --list ];then
cat <<'NAMES'
${listed.stdout.trim()}
NAMES
else
${oracle?`exec ${JSON.stringify(process.execPath)} "${gate}/oracle.mjs"`:'echo launched > step-launched'}
fi
`);
  if(oracle)writeFileSync(join(gate,'oracle.mjs'),`
import { watch } from "node:fs";
import { join } from "node:path";
import { reserve, RESERVATION_ENV } from ${JSON.stringify(new URL("./memory-ledger.ts",import.meta.url).href)};
import { acquireToken } from ${JSON.stringify(new URL("./tokens.mjs",import.meta.url).href)};
import { createProgramOracleResults } from ${JSON.stringify(new URL("../differential/oracle-result-publisher.ts",import.meta.url).href)};
import { programOracleDirectory } from ${JSON.stringify(new URL("../differential/oracle-result-scope.ts",import.meta.url).href)};
import { oracleRecipeIdentity } from ${JSON.stringify(new URL("../differential/oracle-runtime.ts",import.meta.url).href)};
const child=await reserve({bytes:128*2**20,what:"oracle fixture"},{report:console.log});
const release=await acquireToken({project:"oracle-progress"},undefined,2*2**30);
console.log("oracle case entered");
${oracle==='lost'?`const env={...${testEnvironmentHandoff(["NTS_MEMORY_RESERVATION","NTS_GATE_STEP","NTS_GATE_STEP_ATTEMPT","NTS_GATE_STEP_RESULT"])}};delete env[RESERVATION_ENV];
const replacement=await reserve({bytes:128*2**20,what:"oracle takes its own",replaces:child.id},{env,report:console.log});
await new Promise(()=>{watch(process.env.NTS_GATE_RUN_DIR,()=>{});});
replacement.release();`:''}
createProgramOracleResults(join(programOracleDirectory(),"results"),oracleRecipeIdentity()).publish();
release();
child.release();
`);
  const memory=gateFixtureMemory(join(run,'memory'),root,{availableKiB,totalKiB:64_000_000});
  declareOwnMembers(memory,[process.pid]);
  // This arm waits for a measured capture's forecast. An unknown capture
  // asks only for its live margin and would fit beside the runner.
  mkdirSync(memory.NTS_GATE_COSTS_DIR,{recursive:true});
  assert.equal(writeCostHistory(historyFile(memory),{steps:oracle?[{name:'program-oracles',memory:{unit:'token',peak:Math.floor(2*2**30/1.25)}}]:[],jobs:[
    {key:'oracle-dependency-capture',basis:'job',width:1,peak:Math.floor(2*2**30/1.25)},
  ]}),undefined);
  const compiler=join(run,'compiler');writeFileSync(compiler,'startup fixture compiler');
  const {slice,group}=fixtureToolingSlice(t);
  const directory=join(run,'gate-run'),planned=gateEnvironment(base,{run:directory,owned:{
    ...cache.owned,NTS_BIN:compiler,NTS_GATE_STEPS:oracle?'program-oracles':'rustfmt',...memory,NTS_TOOLING_SLICE:slice,CARGO_TARGET_DIR:join(run,'target'),
    ...(oracle==='priority'?{NTS_MEMORY_PRIORITY:'full-check'}:{}),
  }});
  const unit='nts-startup-wait-'+run.split('/').pop()!+'.service';
  const child=spawn('systemd-run',['--user','--slice='+slice,'--quiet','--pipe','--wait','--collect','--unit='+unit,'-p','LimitCORE=0','-p','Nice=19','-p','RuntimeMaxSec=120s','-p','TimeoutStopSec=2',
    ...Object.entries(planned.env).filter((pair):pair is [string,string]=>typeof pair[1]==='string').map(([key,value])=>'--setenv='+key+'='+value),
    '-p','WorkingDirectory='+root,...fixedMembersUnitCommand(['taskset','-c','0-3,6-31',process.execPath,join(gate,'run.mjs')])],{env:fixtureEnvironment(t),stdio:['ignore','pipe','pipe']});
  t.after(()=>{spawnTest('systemctl',['--user','stop',unit],{encoding:'utf8'});});
  const phases=phaseTrace(group,join(run,'trace'));phases.mark('unit started');
  let output='',terminal:{code:number|null;signal:NodeJS.Signals|null}|undefined;
  child.stdout.on('data',bytes=>{output+=bytes;});child.stderr.on('data',bytes=>{output+=bytes;});
  child.on('close',(code,signal)=>{terminal={code,signal};});
  return {root,directory,memory,looked,unit,group,phases,child,pins:join(base.HOME,'.cache/nts-gate/bin-v2'),output:()=>output,terminal:()=>terminal};
}
/**
 * Where a startup case's wall time went: each phase's arrival, with what the
 * fixture's slice had run by then, waited for CPU (some of its tasks
 * runnable, none running) and stalled on memory and IO, through an owned live
 * observation. It is reported with every result and decides nothing.
 */
function phaseTrace(group:string,dir:string){
  const host=hostObservations(ownMemory(dir,{clock:{kind:'live'},cpu:{kind:'live'},pressure:{kind:'live'}}));
  const first=host.cgroupCpuSample(group),marks:string[]=[];
  const seconds=(usec:number)=>(usec/1e6).toFixed(1);
  return {
    mark(name:string){
      const now=host.cgroupCpuSample(group),stalled=(resource:'cpu'|'memory'|'io')=>seconds(now.pressure.resources[resource].some.totalUsec-first.pressure.resources[resource].some.totalUsec);
      marks.push(`${((now.atMs-first.atMs)/1000).toFixed(1)} s: ${name}; fixture CPU ${seconds(now.cpu.usageUsec-first.cpu.usageUsec)} s, waited for CPU ${stalled('cpu')} s, memory ${stalled('memory')} s, IO ${stalled('io')} s`);
    },
    text:()=>'\nphases:\n  '+marks.join('\n  ')+'\n',
  };
}
function pinLeases(root:string):string[]{
  return readdirSync(root).filter(name=>/^[0-9a-f]{64}$/.test(name)).flatMap(name=>readdirSync(join(root,name,'holders')));
}
test("a priority recheck during oracle capture leaves the run live for its first token",async t=>{
  const f=startupRunner(t,4*2**20,"priority"),phases=f.phases;
  t.after(()=>{t.diagnostic(phases.text());});
  const stopped=()=>f.terminal()?f.output()+phases.text():undefined;
  await waitFor("the oracle capture to wait for memory",()=>readLedger(f.memory.NTS_MEMORY_LEDGER).waiting.some(row=>row.what==="oracle dependency capture"),{stopped});
  phases.mark("capture waits for memory");
  const controller=new AbortController();
  const pressure=reserve({bytes:2*2**30,priority:"landing",what:"startup priority control"},{env:f.memory,signal:controller.signal})
    .catch(error=>{if(!controller.signal.aborted)throw error;});
  t.after(async()=>{controller.abort();(await pressure)?.release();});
  await waitFor("the priority recheck to reach the scheduler",()=>existsSync(f.looked),{stopped});
  phases.mark("priority recheck reached the scheduler");
  const before=readLedger(f.memory.NTS_MEMORY_LEDGER);
  const earlySummary=existsSync(join(f.directory,"summary.json"));
  controller.abort();
  (await pressure)?.release();
  ownMemory(dirname(f.memory.NTS_MEMINFO),{availableKiB:32*2**20,totalKiB:64_000_000});
  phases.mark("pressure released, memory raised");
  const log=join(f.directory,"program-oracles.log");
  await waitFor("the oracle step to start or the run to finish",()=>existsSync(log)||!!f.terminal());
  phases.mark(existsSync(log)?"oracle step started":"run ended before its oracle step");
  assert.equal(earlySummary,false,"the gate summarized before sealing and left no reservation for its oracle step");
  assert.equal(before.admitted.filter(row=>row.what.startsWith("gate run ")).length,1);
  await waitFor("the oracle run to finish",()=>!!f.terminal());
  phases.mark("run ended");
  assert.equal(f.terminal()!.code,0,f.output()+(existsSync(log)?readFileSync(log,"utf8"):'\nprogram-oracles.log was not created')+phases.text());
  // The run's own full-check rank must not reach the machine: its step ran
  // inside the fixture's slice, never as a rank root beside every rank's work.
  const step=JSON.parse(readFileSync(join(f.directory,"summary.json"),"utf8")).steps[0];
  assert.ok(step.scope.group.startsWith(f.group+"/"),`the oracle step ran in ${step.scope.group}, outside the fixture's slice ${f.group}`);
  assert.deepEqual(pinLeases(f.pins),[],"successful gate drained its pin lease");
  assert.match(readFileSync(log,"utf8"),/oracle case entered/);
  assert.doesNotMatch(readFileSync(log,"utf8"),/reservation .* has ended/);
  assert.deepEqual(readLedger(f.memory.NTS_MEMORY_LEDGER),{waiting:[],admitted:[]});
});

test("a running oracle step reports the loss of its gate reservation and drains",async t=>{
  const f=startupRunner(t,32*2**20,"lost");
  await waitFor("the oracle run to finish",()=>!!f.terminal());
  assert.equal(f.terminal()!.code,1,f.output());
  assert.deepEqual(pinLeases(f.pins),[],"failed gate drained its pin lease");
  const summary=JSON.parse(readFileSync(join(f.directory,"summary.json"),"utf8")),row=summary.steps[0];
  assert.match(summary.interrupted,/gate run reservation .* ended while the run was active/);
  assert.deepEqual([row.name,row.verdict,row.scope.populated],["program-oracles","NOT RUN",0]);
  assert.match(row.reason,/gate run reservation .* ended while the run was active/);
  assert.match(readFileSync(row.log,"utf8"),/oracle case entered/);
});

/** What a unit's processes have used of the CPU, in seconds, as systemd counts it; NaN once the unit has gone. */
const cpuSeconds=(unit:string)=>Number(spawnTest('systemctl',['--user','show',unit,'-p','CPUUsageNSec','--value'],{encoding:'utf8'}).stdout.trim()||NaN)/1e9;

// Two waits come before a run's first step, both in the memory ledger: the
// run's own reservation, and its startup capture's. No room for the run's
// first block holds the run; room for that block but not for the capture's
// 2 GiB beside it holds the capture.
for (const [where,availableKiB,state,waiting] of [['in the memory ledger',0,'waiting',/memory: gate run .* waits for 1\.0 GiB \(agent\)/],
  ['for its startup capture\'s memory',4*2**20,'admitted',/memory: oracle dependency capture waits for 2\.0 GiB \(agent\)/]] as const) test(`SIGTERM releases a runner waiting ${where}`,async t=>{
  const {root,directory,memory,unit,pins,output,terminal}=startupRunner(t,availableKiB);
  await waitFor(`the run to wait ${where}`,()=>waiting.test(output()),{stopped:()=>terminal()?output():undefined});
  assert.equal(existsSync(join(directory,'summary.json')),false,'the runner is still preparing, not dispatching');
  assert.equal(pinLeases(pins).length,1,'the waiting gate holds its compiler');
  assert.equal(readLedger(memory.NTS_MEMORY_LEDGER)[state].length,1,`the run's reservation is ${state} in the test's own ledger`);
  const signaled=spawnTest('systemctl',['--user','kill','--signal=SIGTERM',unit],{encoding:'utf8'});
  assert.equal(signaled.status,0,signaled.stderr);
  await waitFor('the run to end on SIGTERM',()=>!!terminal());
  assert.equal(terminal()!.code,143,output());
  assert.equal(terminal()!.signal,null,output());
  const summary=JSON.parse(readFileSync(join(directory,'summary.json'),'utf8'));
  assert.equal(summary.interrupted,'signal SIGTERM');
  assert.deepEqual(pinLeases(pins),[],'SIGTERM releases the pin after gate resources drain');
  assert.equal(summary.steps[0].verdict,'NOT RUN');
  assert.equal(existsSync(join(root,'step-launched')),false);
  const remaining=readLedger(memory.NTS_MEMORY_LEDGER);
  if(remaining.waiting.length||remaining.admitted.length){
    assert.match(output(),/memory: gate run .* release (?:could not lock .*within its cleanup bound|cleanup failed; remaining entries left for dead-owner reclamation: cannot lock the memory ledger .*flock ended SIGTERM)/,
      'a deferred cancellation names its lock failure\n'+output());
    ownMemory(dirname(memory.NTS_MEMINFO),{availableKiB:32*2**20,totalKiB:64_000_000});
    const reports:string[]=[];
    const next=await reserve({bytes:128*2**20,what:'after cancelled runner'},{env:memory,report:line=>reports.push(line)});
    next.release();
    assert.match(reports.join('\n'),/dropped gate run .*has exited/,'the next decision reclaims the named fallback');
  }
  assert.deepEqual(readLedger(memory.NTS_MEMORY_LEDGER),{waiting:[],admitted:[]},'its request withdrawn, released or reclaimed\n'+output());
});

// A runner whose launcher has gone writes to a pipe with no reader. Its first
// failed write must stop it: an EPIPE reported to the same dead stderr would
// fail again, a loop that held a core for good and never let SIGTERM in.
test("a runner waiting in the memory ledger stops when its output has no reader, without holding a core",async t=>{
  const {root,directory,memory,unit,child,output,terminal}=startupRunner(t,0);
  await waitFor('the run to wait in the memory ledger',()=>/memory: gate run .* waits for 1\.0 GiB/.test(output()),{stopped:()=>terminal()?output():undefined});
  // Whatever read the run's output has gone.
  child.stdout.destroy();child.stderr.destroy();
  const before=cpuSeconds(unit);let used=0;
  // Its request leaves the queue, as a cleanup removing it would: the run
  // says so as it asks again, and that line has nowhere to go.
  rmSync(join(memory.NTS_MEMORY_LEDGER,'waiting'),{recursive:true,force:true});
  await waitFor('the run to stop by itself once its output has no reader',()=>{
    const now=cpuSeconds(unit);if(!Number.isNaN(now))used=now-before;
    return !!terminal();
  },{timeoutMs:30_000,stopped:()=>used>2?`it used ${used.toFixed(1)} s of CPU after its output lost its reader: it spins`:undefined});
  assert.ok(used<2,`${used.toFixed(1)} s of CPU after its output lost its reader`);
  assert.equal(terminal()!.code,1);
  const summary=JSON.parse(readFileSync(join(directory,'summary.json'),'utf8'));
  assert.equal(summary.interrupted,'its output has no reader');
  assert.equal(summary.steps[0].verdict,'NOT RUN');
  assert.equal(existsSync(join(root,'step-launched')),false);
  assert.deepEqual(readLedger(memory.NTS_MEMORY_LEDGER),{waiting:[],admitted:[]},'its request withdrawn');
});
