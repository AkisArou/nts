import assert from 'node:assert/strict';
import {spawn} from 'node:child_process';
import {existsSync,mkdirSync,readFileSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {test} from 'node:test';
import {activeCommand,inactivitySnapshot,liveInactivityProcfs,processWait,processWaitReader,type CommandObservations,type BoundedEntry,type InactivityProcfs,type ProcessWaitRead} from './active-command.ts';
import {commandObservationFixture} from './command-observations-fixture.ts';
import {fixtureEnvironment} from './test-environment.ts';
import {testScratch} from './test-scratch.ts';
import {spawnTest,waitFor} from './test-wait.ts';
import {readStepInstrument} from './step-result.ts';
import {readProcessStat,type ProcessStat} from '../differential/process-stat/main.ts';

function fixture(t:Parameters<typeof fixtureEnvironment>[0]){
  const root=testScratch(t,'command-observations'),ready=join(root,'ready'),release=join(root,'release');
  const env=fixtureEnvironment(t,{NTS_GATE_STEP:'integrity',NTS_GATE_STEP_ATTEMPT:'controlled',NTS_GATE_STEP_RESULT:join(root,'result.json')});
  // Install the release listener before announcing readiness. Neither branch
  // depends on a timer, CPU progress or how quickly the child gets scheduled.
  const body=`import {watch,existsSync,writeFileSync} from 'node:fs';
const [ready,release]=process.argv.slice(1);
const opened=new Promise(resolve=>{const observer=watch(${JSON.stringify(root)},()=>{if(existsSync(release)){observer.close();resolve();}});});
writeFileSync(ready,'ready');await opened;process.stdout.write('complete');`;
  return {root,ready,release,env,body,frame:()=>readStepInstrument(join(root,'result.json'),'integrity','controlled')};
}
async function ready(f:ReturnType<typeof fixture>,running:Promise<unknown>){
  let stopped=false;void running.finally(()=>{stopped=true;}).catch(()=>{});
  await waitFor('the command release listener to be installed',()=>existsSync(f.ready),{stopped:()=>stopped?'the command exited before readiness':undefined});
}

test('the bridge uses supplied busy activity and time across arbitrarily delayed readiness',async t=>{
  const f=fixture(t),control=commandObservationFixture();
  const running=activeCommand(process.execPath,['--input-type=module','-e',f.body,f.ready,f.release],{cwd:f.root,env:f.env,idleMs:300,observations:control.observations});
  await control.attached;control.clock(9_000_000);await ready(f,running);
  control.sample(9_000_000,{busy:true});control.sample(18_000_000,{busy:true});
  writeFileSync(f.release,'release');const result=await running;
  assert.equal(result.status,0,result.stderr);assert.equal(result.stdout,'complete');assert.equal(result.hung,undefined);assert.equal(result.elapsedMs,18_000_000);assert.equal(f.frame(),undefined);
});

for(const kind of ['hung','runaway','timeout'] as const)test('the bridge publishes the supplied '+kind+' decision after readiness',async t=>{
  const f=fixture(t),control=commandObservationFixture();
  const running=activeCommand(process.execPath,['--input-type=module','-e',f.body,f.ready,f.release],{cwd:f.root,env:f.env,idleMs:300,cpuBudgetSeconds:1,...(kind==='timeout'?{ownCpuSeconds:0.3}:{}),observations:control.observations});
  await control.attached;await ready(f,running);
  control.sample(300,{cpu:kind==='runaway'?100:0,own:kind==='timeout'?30:0});
  assert.equal(f.frame(),undefined,'no frame before the leader exits');
  const result=await running;assert.equal(result.signal,'SIGKILL');assert.ok(result[kind]);
  assert.equal(f.frame()?.kind,kind==='timeout'?undefined:kind);
  assert.equal(f.frame()?.verdict,kind==='timeout'?undefined:'NOT RUN');
});

/** What the snapshot promises of an idle process: its state and wait channel
 * from one instant, asleep in a kernel function or running, or the recorded
 * reads that never settled. Whether it is asleep at that instant is the
 * process's own business: node wakes for its own watchers and tasks. */
function assertWaitGuarantee(captured:{state?:string;wchan?:string;wait?:{unavailable:string;reads:ProcessWaitRead[]}}){
  if(captured.wait){
    assert.equal(captured.state,undefined);assert.equal(captured.wchan,undefined);
    assert.match(captured.wait.unavailable,/^no paired read settled \([123] attempted\)$/);
    assert.ok(captured.wait.reads.length>=1&&captured.wait.reads.length<=3);
    return;
  }
  assert.match(captured.state!,/^[SR]\b/);
  if(captured.state!.startsWith('S'))assert.match(captured.wchan!,/^[A-Za-z_]\w*$/);
  else assert.equal(captured.wchan,'0');
}

type Mark=readonly [state:string,voluntary:number,nonvoluntary:number];
/** A scripted /proc: each read answers the next line of its file's script. */
function scriptedProc(script:readonly (readonly [before:Mark,wchan:string,after:Mark])[]){
  const reads:string[]=[];
  const status=([state,voluntary,nonvoluntary]:Mark)=>
    `Name:\tnode\nState:\t${state}\nTgid:\t51\nvoluntary_ctxt_switches:\t${voluntary}\nnonvoluntary_ctxt_switches:\t${nonvoluntary}\n`;
  const lines=script.flatMap(([before,wchan,after])=>[['status',status(before)],['wchan',wchan+'\n'],['status',status(after)]] as const);
  return {reads,read(file:'status'|'wchan'){
    const next=lines[reads.length];
    assert.ok(next,'read past the script');assert.equal(file,next[0]);
    reads.push(file);
    return next[1];
  }};
}
const asleep='S (sleeping)',running='R (running)';
const mark=([state,voluntary,nonvoluntary]:Mark)=>({state,voluntary,nonvoluntary});
const never=()=>false;

test('a process that stays asleep is recorded with its wait channel',()=>{
  const proc=scriptedProc([[[asleep,10,2],'do_epoll_wait',[asleep,10,2]]]);
  assert.deepEqual(processWait(proc.read,never),{state:asleep,wchan:'do_epoll_wait'});
});

test('a process woken between its state and wchan reads is recorded running',()=>{
  const proc=scriptedProc([[[asleep,10,2],'0',[running,10,2]],[[running,10,2],'0',[running,10,2]]]);
  assert.deepEqual(processWait(proc.read,never),{state:running,wchan:'0'});
  assert.deepEqual(proc.reads,['status','wchan','status','status','wchan','status']);
});

test('a process woken between its reads and asleep again is recorded with its wait channel',()=>{
  const proc=scriptedProc([[[asleep,10,2],'0',[asleep,11,2]],[[asleep,11,2],'do_epoll_wait',[asleep,11,2]]]);
  assert.deepEqual(processWait(proc.read,never),{state:asleep,wchan:'do_epoll_wait'});
});

test('a process stopped and resumed between its reads is read again, though its state reads the same',()=>{
  const proc=scriptedProc([[[asleep,10,2],'do_signal_stop',[asleep,12,2]],[[asleep,12,2],'do_epoll_wait',[asleep,12,2]]]);
  assert.deepEqual(processWait(proc.read,never),{state:asleep,wchan:'do_epoll_wait'});
  assert.equal(proc.reads.length,6);
});

test('a process preempted between its reads is read again',()=>{
  const proc=scriptedProc([[[running,10,2],'0',[running,10,3]],[[running,10,3],'0',[running,10,3]]]);
  assert.deepEqual(processWait(proc.read,never),{state:running,wchan:'0'});
  assert.equal(proc.reads.length,6);
});

test('an asleep state whose wait channel reads 0 with unchanged marks is never published',()=>{
  // A non-dumpable process blocked in a pipe read: its marks never move, but
  // the kernel withholds its wait channel. Only the state check rejects it.
  const hidden=[[asleep,18,23],'0',[asleep,18,23]] as const;
  const proc=scriptedProc([hidden,hidden,hidden]);
  const read={before:mark([asleep,18,23]),wchan:'0',after:mark([asleep,18,23])};
  assert.deepEqual(processWait(proc.read,never),{unavailable:'no paired read settled (3 attempted)',reads:[read,read,read]});
  assert.equal(proc.reads.length,9);
});

test('a wait that never settles is recorded unavailable after three paired reads',()=>{
  const flapping=[[asleep,10,2],'0',[running,10,2]] as const;
  const proc=scriptedProc([flapping,flapping,flapping]);
  const read={before:mark([asleep,10,2]),wchan:'0',after:mark([running,10,2])};
  assert.deepEqual(processWait(proc.read,never),{unavailable:'no paired read settled (3 attempted)',reads:[read,read,read]});
  assert.equal(proc.reads.length,9);
});

test('an expired snapshot deadline stops re-reading an unsettled wait',()=>{
  const proc=scriptedProc([[[running,10,2],'do_epoll_wait',[asleep,11,2]]]);
  assert.deepEqual(processWait(proc.read,()=>true),{unavailable:'no paired read settled (1 attempted)',
    reads:[{before:mark([running,10,2]),wchan:'do_epoll_wait',after:mark([asleep,11,2])}]});
});

/** A scripted procfs for one inactivity snapshot: leader 51, born at 100,
 * with one owned child 52. Each test replaces the read it faults. */
const birth={version:1,pid:51,started:100,boot:'scripted'} as const;
const owned=(pid:number,over:Partial<ProcessStat>={}):ProcessStat=>({parent:pid===51?1:51,group:51,session:51,cpu:0,own:0,started:100,
  busy:false,live:true,state:'S',comm:'node',...over});
const scriptedSnapshotProc=(over:Partial<InactivityProcfs>={}):InactivityProcfs=>({
  stat:pid=>pid===51||pid===52?owned(pid):undefined,survey:pid=>pid===52?owned(pid):undefined,pids:()=>[51,52],
  wait:()=>({state:asleep,wchan:'do_epoll_wait'}),fds:pid=>({entries:[{fd:'3',target:`/held/${pid}`}],omitted:0}),cgroup:()=>undefined,...over});
type SnapshotReport={leader:number;processes:{pid:number;disposition?:string;unavailable?:string;fds?:unknown}[];scanIncomplete?:true;unavailable?:string};
const scriptedSnapshot=(procfs:InactivityProcfs,now:()=>number=()=>0)=>
  JSON.parse(inactivitySnapshot(birth,'node',[],now,procfs)) as SnapshotReport;
const eio=()=>Object.assign(new Error('EIO: i/o error, read'),{code:'EIO'});
const captured=(pid:number)=>({pid,comm:'node',state:asleep,wchan:'do_epoll_wait',fds:{entries:[{fd:'3',target:`/held/${pid}`}],omitted:0}});

test('an inactivity snapshot records its leader and owned child',()=>{
  assert.deepEqual(scriptedSnapshot(scriptedSnapshotProc()),{leader:51,processes:[captured(51),captured(52)]});
});

test('an unreadable leader stat keeps the processes list and the owned child',()=>{
  let reads=0;
  const report=scriptedSnapshot(scriptedSnapshotProc({stat:pid=>{if(pid===51&&reads++===0)throw eio();return owned(pid);}}));
  assert.deepEqual(report.processes,[{pid:51,disposition:'stat unreadable before capture',unavailable:'Error: EIO: i/o error, read'},captured(52)]);
  assert.equal(report.unavailable,'leader stat unreadable before capture: Error: EIO: i/o error, read');
  assert.equal(report.scanIncomplete,undefined);
});

test('a process listing that fails partway keeps what it captured and names the fault',()=>{
  const report=scriptedSnapshot(scriptedSnapshotProc({pids:function*(){yield 51;yield 52;throw eio();}}));
  assert.deepEqual(report.processes,[captured(51),captured(52)]);
  assert.equal(report.unavailable,'process listing failed during capture: Error: EIO: i/o error, read');
  assert.equal(report.scanIncomplete,true);
});

test('a command group whose identity changed is not this command\'s evidence',()=>{
  for(const [stage,stat] of [
    ['before capture',(pid:number)=>owned(pid,{started:999})],
    ['during capture',(()=>{let leaderReads=0;return (pid:number)=>owned(pid,pid===51&&leaderReads++>0?{started:999}:{});})()],
  ] as const){
    const report=scriptedSnapshot(scriptedSnapshotProc({stat}));
    assert.deepEqual(report.processes,[]);
    assert.equal(report.unavailable,`command group changed ${stage}: Error: refusing to stop a changed command group (PID 51)`);
  }
});

/** Records which procfs reads a snapshot starts, in order. */
function readLog(over:Partial<InactivityProcfs>={}){
  const reads:string[]=[],proc=scriptedSnapshotProc(over);
  return {reads,procfs:{...proc,
    stat:(pid:number)=>{reads.push(`stat ${pid}`);return proc.stat(pid);},
    pids:()=>{reads.push('pids');return proc.pids();},
    wait:(pid:number,expired:()=>boolean)=>{reads.push(`wait ${pid}`);return proc.wait(pid,expired);},
    fds:(pid:number,expired:()=>boolean)=>{reads.push(`fds ${pid}`);return proc.fds(pid,expired);}} satisfies InactivityProcfs};
}

test('a clock fault ends the snapshot with its processes list and names the fault',()=>{
  let reads=0;
  const log=readLog();
  const report=scriptedSnapshot(log.procfs,()=>{if(reads++===0)return 0;throw Error('clock gone');});
  assert.deepEqual(log.reads,['stat 51','stat 51'],'no listing starts once the clock has failed');
  assert.deepEqual(report.processes,[]);
  assert.equal(report.unavailable,'clock unreadable during capture: Error: clock gone');
  assert.equal(report.scanIncomplete,true);
  const before=scriptedSnapshot(scriptedSnapshotProc(),()=>{throw Error('clock gone');});
  assert.deepEqual(before,{leader:51,processes:[],scanIncomplete:true,unavailable:'clock unreadable before capture: Error: clock gone'});
});

test('a deadline that passes during the leader\'s wait read starts neither listing',()=>{
  let clock=0;
  const log=readLog({wait:(_pid,expired)=>{clock=1_000_000;assert.ok(expired());return {state:asleep,wchan:'do_epoll_wait'};}});
  const report=scriptedSnapshot(log.procfs,()=>clock);
  assert.deepEqual(log.reads,['stat 51','wait 51','stat 51','stat 51']);
  assert.deepEqual(report.processes,[{pid:51,comm:'node',state:asleep,wchan:'do_epoll_wait',
    fds:{unavailable:'deadline expired before the descriptor listing'}}]);
  assert.equal(report.scanIncomplete,true);
  assert.equal(report.unavailable,undefined);
});

test('the live procfs reader is the default inactivity reader',()=>{
  assert.equal(liveInactivityProcfs.stat(process.pid)?.comm,readProcessStat(process.pid)?.comm);
  assert.ok([...liveInactivityProcfs.pids()].includes(process.pid));
});

test('a live process that stops itself between its reads is never published asleep in its stop',async t=>{
  const root=testScratch(t,'process-wait'),trigger=join(root,'trigger'),ready=join(root,'ready');
  mkdirSync(trigger);
  const env=fixtureEnvironment(t,{});
  // Waits in epoll; the trigger makes it stop itself once, as a selector
  // endpoint does, so SIGCONT returns it to the same wait.
  const child=spawn(process.execPath,['-e',`const {watch,writeFileSync}=require('node:fs');
const [trigger,ready]=process.argv.slice(1);let stopped=false;
watch(trigger,()=>{if(!stopped){stopped=true;process.kill(process.pid,'SIGSTOP');}});
writeFileSync(ready,'ready');`,trigger,ready],{env,stdio:'ignore'});
  t.after(()=>{child.kill('SIGKILL');});
  const pid=child.pid!,read=processWaitReader(pid);
  await waitFor('the child to install its trigger',()=>existsSync(ready));
  // Back in its own wait means switched out there: the wchan no longer
  // unwinds the stop's stack, and that switch is counted.
  const inOwnWait=()=>{const wait=processWait(read,never);return 'state' in wait&&wait.state.startsWith('S')&&wait.wchan!=='do_signal_stop';};
  await waitFor('the child to wait in its own epoll',inOwnWait);
  // The paired read is synchronous, so a child process waits for each move.
  const awaitChild=(want:'stopped'|'in its own wait')=>{
    const source=`import {processWait,processWaitReader} from ${JSON.stringify(new URL('./active-process.ts',import.meta.url).href)};
import {waitFor} from ${JSON.stringify(new URL('./test-wait.ts',import.meta.url).href)};
const [pid,want]=process.argv.slice(1),read=processWaitReader(Number(pid));
const at=wait=>'state' in wait&&(want==='stopped'?wait.state.startsWith('T')&&wait.wchan==='do_signal_stop':wait.state.startsWith('S')&&wait.wchan!=='do_signal_stop');
await waitFor('the child to be '+want,()=>at(processWait(read,()=>false)));`;
    const moved=spawnTest(process.execPath,['--input-type=module','-e',source,String(pid),want],{cwd:root,encoding:'utf8',env},`wait for the child to be ${want}`);
    assert.equal(moved.status,0,moved.stderr);
  };
  let reads=0,stoppedWchan:string|undefined;
  const result=processWait(file=>{
    reads++;
    if(reads===2){writeFileSync(join(trigger,'stop'),'stop');awaitChild('stopped');return stoppedWchan=read(file);}
    if(reads===3){child.kill('SIGCONT');awaitChild('in its own wait');}
    return read(file);
  },never);
  assert.equal(stoppedWchan?.trim(),'do_signal_stop','the first paired read saw the stop');
  assert.notDeepEqual(result,{state:asleep,wchan:'do_signal_stop'},'published asleep in its stop');
  assert.ok(reads>3,'the stopped read was rejected and read again');
  assertWaitGuarantee('unavailable' in result?{wait:result}:result);
});

const sleepingProcess=`const {existsSync,openSync,renameSync,watch,writeFileSync,writeSync}=require('node:fs');
const [ready,held,count,release,end]=process.argv.slice(1);
for(let fd=0;fd<Number(count);fd++)openSync(held,'r');
watch(held,()=>{});
if(release)watch(require('node:path').dirname(ready),()=>{
  if(existsSync(release)){
    writeSync(1,'final output');
    if(end==='kill')process.kill(process.pid,'SIGKILL');
    else process.exit(0);
  }
});
writeFileSync(ready+'.pending',String(process.pid));
renameSync(ready+'.pending',ready);`;

for(const mode of ['standalone','grandchild','exited leader','self-killed leader'] as const)test(`an inactivity observation and its owned group (${mode})`,async t=>{
  const f=fixture(t),control=commandObservationFixture();
  const descendants=mode!=='standalone',selfKilled=mode==='self-killed leader',leaderExits=mode==='exited leader'||selfKilled;
  const held=join(f.root,'held'),childHeld=join(f.root,'child-held'),childReady=join(f.root,'child-ready');
  writeFileSync(held,'parent resource');writeFileSync(childHeld,'child resource');
  const spawn=descendants?`require('node:child_process').spawn(process.execPath,['-e',${JSON.stringify(sleepingProcess)},${JSON.stringify(childReady)},${JSON.stringify(childHeld)},'1'],{stdio:'ignore'});`:'';
  const args=[f.ready,held,descendants?'1':'80',f.release,selfKilled?'kill':'exit'];
  const abort=new AbortController();
  let readingBound=false,readSampleClock=false;
  const observations={...control.observations,now:()=>{
    const now=control.observations.now();
    if(!readingBound)return now;
    if(!readSampleClock){readSampleClock=true;return now;}
    readingBound=false;
    // The sample has decided on inactivity and is starting its diagnostic
    // capture. Release the child and observe its exit before the signal fence.
    const pid=control.group()!;
    assert.ok(readProcessStat(pid)?.live);
    const releaseSource=`import {writeFileSync} from 'node:fs';
import {waitFor} from ${JSON.stringify(new URL('./test-wait.ts',import.meta.url).href)};
import {readProcessStat} from ${JSON.stringify(new URL('../differential/process-stat/main.ts',import.meta.url).href)};
const [release,pid]=process.argv.slice(1);
writeFileSync(release,'release');
await waitFor('the leader to exit in the kernel',()=>!readProcessStat(Number(pid))?.live);`;
    const released=spawnTest(process.execPath,['--input-type=module','-e',releaseSource,f.release,String(pid)],{
      cwd:f.root,encoding:'utf8',env:f.env},'release the command leader during its inactivity snapshot');
    assert.equal(released.status,0,released.stderr);
    assert.equal(readProcessStat(pid)?.state,'Z','the supervisor has not reaped its exited leader yet');
    assert.ok(readProcessStat(Number(readFileSync(childReady,'utf8')))?.live,'the grandchild outlives its leader');
    return now;
  }};
  const running=activeCommand(process.execPath,['-e',spawn+sleepingProcess,...args],{
    cwd:f.root,env:f.env,idleMs:300,observations,signal:abort.signal});
  t.after(async()=>{abort.abort();await running;});
  await control.attached;
  await ready(f,running);
  const pid=control.group()!;
  const isSleeping=(pid:number)=>readProcessStat(pid)?.state==='S';
  await waitFor('the command to wait for file events',()=>isSleeping(pid));
  let child:number|undefined;
  if(descendants){
    await waitFor('the grandchild to announce readiness',()=>existsSync(childReady));
    child=Number(readFileSync(childReady,'utf8'));
    await waitFor('the grandchild to wait for file events',()=>isSleeping(child!));
  }
  readingBound=leaderExits;
  control.sample(300);
  const result=await running;
  assert.equal(result.signal,mode==='exited leader'?null:'SIGKILL');
  if(leaderExits){
    assert.equal(readingBound,false,'the leader ended during the diagnostic capture');
    assert.equal(result.status,selfKilled?null:0);
    assert.equal(result.stdout,'final output');
    assert.equal(result.hung,undefined);
    assert.equal(f.frame(),undefined);
    assert.ok(!readProcessStat(child!)?.live,'cleanup stopped the leftover grandchild');
    return;
  }
  assert.equal(f.frame()?.verdict,'NOT RUN');
  const hung=result.hung;
  assert.ok(hung,'the command reports its inactivity stop');
  assert.equal(f.frame()?.reason,hung);
  assert.doesNotMatch(hung,/[\r\n]/);
  assert.ok(hung.includes('; command inactivity snapshot: '),hung);
  const snapshot=JSON.parse(hung.split('; command inactivity snapshot: ')[1]!) as {
    leader:number;processes:{pid:number;comm:string;state?:string;wchan?:string;wait?:{unavailable:string;reads:ProcessWaitRead[]};
      disposition?:string;fds:{entries:{fd:string;target:string}[];omitted:number}}[]
  };
  assert.equal(snapshot.leader,pid);
  assert.ok(Array.isArray(snapshot.processes),hung);
  const check=(member:number,target:string)=>{
    const captured=snapshot.processes.find(record=>record.pid===member);
    assert.ok(captured,hung);
    assert.match(captured.comm,/node/i);
    assertWaitGuarantee(captured);
    assert.ok(captured.fds.entries.some(entry=>entry.target===target),hung);
    return captured.fds;
  };
  const fds=check(pid,held);
  if(!descendants){
    assert.equal(fds.entries.length,64);assert.ok(fds.omitted>=16);
    // The cap keeps the lowest descriptors: stdio and the runtime's own
    // pipes and event descriptors, opened before the fixture's held files.
    const numbers=fds.entries.map(entry=>Number(entry.fd));
    assert.deepEqual(numbers,[...numbers].sort((a,b)=>a-b),hung);
    assert.deepEqual(numbers.slice(0,10),[0,1,2,3,4,5,6,7,8,9],hung);
  }
  if(child)check(child,childHeld);
});

test('a clock fault during a live inactivity snapshot keeps its processes list and names the fault',async t=>{
  const f=fixture(t),control=commandObservationFixture();
  // Armed for the inactivity sample: its own reading, the snapshot's
  // deadline, then the snapshot's first deadline check, which faults.
  let armed=false,calls=0;
  const observations={...control.observations,now:()=>{
    if(armed&&++calls===3)throw Error('clock gone');
    return control.observations.now();
  }};
  const running=activeCommand(process.execPath,['--input-type=module','-e',f.body,f.ready,f.release],{cwd:f.root,env:f.env,idleMs:300,observations});
  try{
    await control.attached;await ready(f,running);
    armed=true;control.sample(300);
    const hung=(await running).hung;
    assert.ok(hung,'the command reports its inactivity stop');
    assert.ok(hung.includes('; command inactivity snapshot: '),hung);
    const snapshot=JSON.parse(hung.split('; command inactivity snapshot: ')[1]!) as SnapshotReport;
    assert.ok(Array.isArray(snapshot.processes),hung);
    assert.equal(snapshot.unavailable,'clock unreadable during capture: Error: clock gone',hung);
  }finally{writeFileSync(f.release,'release');await running;}
});

test('every missing command observation fails before any live process can be started',async t=>{
  const f=fixture(t),control=commandObservationFixture();
  for(const name of ['now','frequency','initialCpu','entryReady','watch'] as const){
    const partial={...control.observations,[name]:undefined} as unknown as CommandObservations;
    await assert.rejects(activeCommand('/must-not-be-started',[],{cwd:f.root,env:f.env,observations:partial}),/command observation/);
    assert.equal(f.frame()?.kind,'tooling-setup');
  }
});

test('the bridge takes its initial CPU counter from the supplied capability',async t=>{
  const f=fixture(t),control=commandObservationFixture(12);
  const running=activeCommand(process.execPath,['--input-type=module','-e',f.body,f.ready,f.release],{cwd:f.root,env:f.env,idleMs:300,observations:control.observations});
  try{
    await control.attached;await ready(f,running);
    control.sample(300,{cpu:12});
    await running;
    assert.equal(f.frame()?.kind,'hung','an unchanged initial counter supplies no progress');
  }finally{writeFileSync(f.release,'release');await running;}
});

test('boundedEntry that never becomes ready ends only as a setup instrument failure',async t=>{
  const f=fixture(t),control=commandObservationFixture();control.entry(false);
  const running=activeCommand(process.execPath,['--input-type=module','-e',f.body,f.ready,f.release],{
    cwd:f.root,env:f.env,idleMs:50,boundedEntry:{startupMs:60_000,ready:()=>false},observations:control.observations});
  const failed=assert.rejects(running,/bounded worker did not enter within its 60000 ms startup bound/);
  await control.attached;await ready(f,running);
  control.sample(60_000);
  await failed;
  assert.equal(f.frame()?.kind,'tooling-setup');
  assert.equal(f.frame()?.verdict,'INSTRUMENT');
});


test('a bounded entry cannot omit readiness or its startup bound',async t=>{
  const f=fixture(t);
  for(const boundedEntry of [{startupMs:60_000},{ready:()=>true}]){
    await assert.rejects(activeCommand('/must-not-start-with-incomplete-entry',[],{
      cwd:f.root,env:f.env,boundedEntry:boundedEntry as unknown as BoundedEntry}),/bounded entry capability is incomplete/);
    assert.equal(f.frame()?.kind,'tooling-setup');
  }
});
