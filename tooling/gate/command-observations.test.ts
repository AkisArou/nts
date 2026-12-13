import assert from 'node:assert/strict';
import {existsSync,readFileSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {test} from 'node:test';
import {activeCommand,processWait,PROCESS_WAIT_ATTEMPTS,type CommandObservations,type BoundedEntry,type ProcessWaitRead} from './active-command.ts';
import {commandObservationFixture} from './command-observations-fixture.ts';
import {fixtureEnvironment} from './test-environment.ts';
import {testScratch} from './test-scratch.ts';
import {spawnTest,waitFor} from './test-wait.ts';
import {readStepInstrument} from './step-result.ts';
import {readProcessStat} from '../differential/process-stat/main.ts';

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
    assert.match(captured.wait.unavailable,/^no paired read settled \([1-9]\d* attempted\)$/);
    assert.ok(captured.wait.reads.length>=1&&captured.wait.reads.length<=PROCESS_WAIT_ATTEMPTS);
    return;
  }
  assert.match(captured.state!,/^[SR]\b/);
  if(captured.state!.startsWith('S'))assert.match(captured.wchan!,/^[A-Za-z_]\w*$/);
  else assert.equal(captured.wchan,'0');
}

/** A scripted /proc: each read answers the next line of its file's script. */
function scriptedProc(script:readonly (readonly [state:string,wchan:string,stateAgain:string])[]){
  const reads:string[]=[];
  const lines=script.flatMap(([state,wchan,stateAgain])=>[['status',state],['wchan',wchan],['status',stateAgain]] as const);
  return {reads,read(file:'status'|'wchan'){
    const next=lines[reads.length];
    assert.ok(next,'read past the script');assert.equal(file,next[0]);
    reads.push(file);
    return file==='status'?`Name:\tnode\nState:\t${next[1]}\nTgid:\t51\n`:next[1]+'\n';
  }};
}
const asleep='S (sleeping)',running='R (running)';
const never=()=>false;

test('a process that stays asleep is recorded with its wait channel',()=>{
  const proc=scriptedProc([[asleep,'do_epoll_wait',asleep]]);
  assert.deepEqual(processWait(proc.read,never),{state:asleep,wchan:'do_epoll_wait'});
});

test('a process woken between its state and wchan reads is recorded running',()=>{
  const proc=scriptedProc([[asleep,'0',running],[running,'0',running]]);
  assert.deepEqual(processWait(proc.read,never),{state:running,wchan:'0'});
  assert.deepEqual(proc.reads,['status','wchan','status','status','wchan','status']);
});

test('a process woken between its reads and asleep again is recorded with its wait channel',()=>{
  const proc=scriptedProc([[asleep,'0',asleep],[asleep,'do_epoll_wait',asleep]]);
  assert.deepEqual(processWait(proc.read,never),{state:asleep,wchan:'do_epoll_wait'});
});

test('a wait that never settles is recorded unavailable with its bounded reads',()=>{
  const flapping=[asleep,'0',running] as const;
  const proc=scriptedProc(Array.from({length:PROCESS_WAIT_ATTEMPTS},()=>flapping));
  assert.deepEqual(processWait(proc.read,never),{
    unavailable:`no paired read settled (${PROCESS_WAIT_ATTEMPTS} attempted)`,
    reads:Array.from({length:PROCESS_WAIT_ATTEMPTS},()=>({state:asleep,wchan:'0',stateAgain:running}))});
  assert.equal(proc.reads.length,3*PROCESS_WAIT_ATTEMPTS);
});

test('an expired snapshot deadline stops re-reading an unsettled wait',()=>{
  const proc=scriptedProc([[running,'do_epoll_wait',asleep]]);
  assert.deepEqual(processWait(proc.read,()=>true),{
    unavailable:'no paired read settled (1 attempted)',reads:[{state:running,wchan:'do_epoll_wait',stateAgain:asleep}]});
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
  const check=(member:number,target:string)=>{
    const captured=snapshot.processes.find(record=>record.pid===member);
    assert.ok(captured,hung);
    assert.match(captured.comm,/node/i);
    assertWaitGuarantee(captured);
    assert.ok(captured.fds.entries.some(entry=>entry.target===target),hung);
    return captured.fds;
  };
  const fds=check(pid,held);
  if(!descendants){assert.equal(fds.entries.length,64);assert.ok(fds.omitted>=16);}
  if(child)check(child,childHeld);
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
