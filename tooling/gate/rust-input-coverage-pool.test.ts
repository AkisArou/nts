import assert from 'node:assert/strict';
import {spawn} from 'node:child_process';
import {EventEmitter} from 'node:events';
import type {Worker} from 'node:worker_threads';
import {test} from 'node:test';
import {fileURLToPath} from 'node:url';
import {validateCaptures,captureSession,captureWidth,capturePool,captureCost,WORKER_BASE_BYTES,type CaptureJob,type CommandRegistration} from './rust-input-coverage-pool.ts';
import {followedJob,standIns,standInJob as job} from './rust-input-coverage-pool-fixture.ts';
import {RUNAWAY_FACTOR,admissionPeaks,runawayBound,stepForecast,type CostHistory} from './step-scheduling.ts';
import {fixtureEnvironment} from './test-environment.ts';
import {waitFor} from './test-wait.ts';
import type {CommandCloser} from '../differential/command-entry/main.ts';

const COMMAND=new URL('./rust-input-coverage-command-fixture.ts',import.meta.url);
const unbounded=(width:number)=>({width,memoryBytes:Number.POSITIVE_INFINITY});
/** A failed assertion still ends the stand-ins and settles the call. */
function cleanup(t:{after:(fn:()=>Promise<void>)=>void},pool:ReturnType<typeof standIns>,run?:Promise<unknown>){
  t.after(async()=>{await pool.stop();await run?.catch(()=>{});});
}

test('captures run at once up to the width, largest first, and return in their own order',async t=>{
  const costs:Record<string,number>={a:30,b:5,c:60,d:10,e:20};
  const pool=standIns({hold:true});
  const run=validateCaptures({jobs:['a','b','c','d','e'].map(file=>job(file)),pool:unbounded(3),cost:entry=>costs[entry.file]!,create:pool.create});
  cleanup(t,pool,run);
  await waitFor('three captures started',()=>pool.started.length===3);
  assert.deepEqual(pool.dispatched,['c','a','e'],'the largest start first, as many as the width');
  pool.release('c');
  await waitFor('a fourth capture started',()=>pool.started.length===4);
  assert.deepEqual(pool.dispatched,['c','a','e','d'],'a freed worker takes the next largest');
  pool.drain();
  assert.deepEqual((await run).map(result=>result.file),['a','b','c','d','e']);
  assert.deepEqual(pool.dispatched,['c','a','e','d','b']);
  assert.equal(pool.peak(),3);
  assert.equal(pool.workers.length,3);
  assert.equal(pool.exited.length,3,'no worker outlives the call');
});

test('a capture waits until the costs in flight leave it room; alone, any capture runs',async t=>{
  const costs:Record<string,number>={big:40,'small-1':10,'small-2':10,'small-3':10};
  const pool=standIns({hold:true});
  // Room for the big one alone, or the three small ones together.
  const run=validateCaptures({jobs:Object.keys(costs).map(file=>job(file)),pool:{width:4,memoryBytes:35},cost:entry=>costs[entry.file]!,create:pool.create});
  cleanup(t,pool,run);
  await waitFor('the big capture started',()=>pool.started.length===1);
  assert.deepEqual(pool.dispatched,['big'],'nothing else fits beside the big capture');
  pool.release('big');
  await waitFor('the small captures started',()=>pool.started.length===4);
  assert.deepEqual(pool.held(),['small-1','small-2','small-3'],'the small ones run together');
  pool.drain();
  assert.deepEqual((await run).map(result=>result.file),['big','small-1','small-2','small-3']);
  assert.equal(pool.peak(),3);
  assert.equal(pool.exited.length,pool.workers.length);
});

test('a worker killed mid-capture fails the call naming its capture; every worker has exited',async t=>{
  const pool=standIns({hold:true,kill:'killed'});cleanup(t,pool);
  await assert.rejects(validateCaptures({jobs:['a','killed'].map(file=>job(file)),pool:unbounded(2),cost:()=>1,create:pool.create}),
    /rust-inputs coverage of killed: its worker exited 1 before its result/);
  assert.ok(pool.started.includes('killed'),'the capture was in flight when its worker died');
  assert.equal(pool.exited.length,pool.workers.length,'no worker outlives the failed call');
});

test('a capture its worker cannot validate fails the call by name, keeping the error code',async()=>{
  const pool=standIns();
  const failure=await validateCaptures({jobs:[job('good'),job('bad','error')],pool:unbounded(2),cost:()=>1,create:pool.create})
    .then(()=>undefined,(error:unknown)=>error as Error&{code?:string});
  assert.match(String(failure?.message),/rust-inputs coverage of bad: unreadable raw/);
  assert.equal(failure?.code,'ENOSPC','a disk-full capture stays disk-full');
  assert.equal(pool.exited.length,pool.workers.length);
});

test('a worker that cannot start, or a capture that cannot be sent, fails the call by its name; nothing is left unhandled',async t=>{
  const unhandled:unknown[]=[],record=(reason:unknown)=>{unhandled.push(reason);};
  process.on('unhandledRejection',record);
  try{
    // The first capture is in flight when the thread for the second cannot be made.
    const pool=standIns({hold:true});cleanup(t,pool);let made=0;
    const create=()=>{
      if(made++===1)throw Object.assign(Error('Worker initialization failure: EAGAIN'),{code:'ERR_WORKER_INIT_FAILED'});
      return pool.create();
    };
    const failure=await validateCaptures({jobs:[job('first'),job('second')],pool:unbounded(2),cost:entry=>entry.file==='first'?2:1,create})
      .then(()=>undefined,(error:unknown)=>error as Error&{code?:string});
    assert.match(String(failure?.message),/rust-inputs coverage of second: its worker could not start: Worker initialization failure: EAGAIN/);
    assert.equal(failure?.code,'ERR_WORKER_INIT_FAILED');
    assert.deepEqual(pool.dispatched,['first'],'the first capture was in flight');
    assert.equal(pool.exited.length,pool.workers.length,'the started worker is stopped');
    // A capture the structured clone refuses, handed out from a result's handler.
    const sending=standIns();
    const unsendable={...job('unsendable'),capture:{...job('unsendable').capture,raw:(()=>'') as unknown as string}} as CaptureJob;
    await assert.rejects(validateCaptures({jobs:[job('first'),unsendable],pool:unbounded(1),cost:entry=>entry.file==='first'?2:1,create:sending.create}),
      /rust-inputs coverage of unsendable: it could not be sent to its worker/);
    assert.equal(sending.exited.length,sending.workers.length);
    await new Promise(resolve=>setImmediate(resolve));
    assert.deepEqual(unhandled,[]);
  }
  finally{process.off('unhandledRejection',record);}
});

test('cancelling the call ends its workers',async t=>{
  const pool=standIns({hold:true}),cancel=new AbortController();
  const run=validateCaptures({jobs:[job('a'),job('b')],pool:unbounded(2),cost:()=>1,create:pool.create,signal:cancel.signal});
  cleanup(t,pool,run);
  await waitFor('both captures started',()=>pool.started.length===2);
  cancel.abort(Error('stopped'));
  await assert.rejects(run,/stopped/);
  assert.equal(pool.workers.length,2);
  assert.equal(pool.exited.length,2,'no worker outlives a cancelled call');
});

test('the owning command\'s cancellation fails the call, and its drain returns only once every worker has exited',async t=>{
  const pool=standIns({hold:true});let closer:CommandCloser|undefined,released=false;
  const register:CommandRegistration=(_name,owner)=>{closer=owner;return()=>{released=true;};};
  const run=validateCaptures({jobs:[job('a'),job('b')],pool:unbounded(2),cost:()=>1,create:pool.create,register});
  cleanup(t,pool,run);
  await waitFor('both captures started',()=>pool.started.length===2);
  closer!.cancel!({kind:'signal',signal:'SIGTERM'});
  await closer!.close({reason:{kind:'signal',signal:'SIGTERM'},code:143,failures:[]});
  assert.equal(pool.alive(),0,'the drain waited for the workers');
  await assert.rejects(run,/rust-inputs coverage: cancelled by SIGTERM/);
  assert.ok(released,'the call gives its registration back');
});

/** Run the command fixture in `mode`; `ready` says when to send it SIGTERM, if the test sends one. */
async function command(t:Parameters<typeof fixtureEnvironment>[0],args:string[],ready?:(output:string)=>boolean){
  const child=spawn(process.execPath,[fileURLToPath(COMMAND),...args],{env:fixtureEnvironment(t),stdio:['ignore','pipe','pipe']});
  let output='',errors='',closed:{status:number|null;signal:NodeJS.Signals|null}|undefined,launchError:Error|undefined;
  child.stdout.on('data',part=>{output+=part;});child.stderr.on('data',part=>{errors+=part;});
  child.on('error',error=>{launchError=error;});child.on('close',(status,signal)=>{closed={status,signal};});
  try{
    if(ready){
      await waitFor('the command ready for its signal',()=>ready(output),
        {stopped:()=>launchError?.message??(closed?'the command exited first: '+errors:undefined)});
      child.kill('SIGTERM');
    }
    await waitFor('the command\'s exit',()=>closed!==undefined,{stopped:()=>launchError?.message});
    return {closed:closed!,output,errors};
  }
  finally{if(!closed){child.kill('SIGKILL');await waitFor('the command\'s cleanup',()=>closed!==undefined);}}
}

test('a signal to the command drains the pool before the capture its workers read is removed',async t=>{
  const {closed,output,errors}=await command(t,[],output=>(output.match(/^started /gm)??[]).length===2);
  assert.deepEqual(closed,{status:143,signal:null},errors);
  assert.match(output,/^capture removed with 0 workers alive$/m);
  assert.doesNotMatch(output,/results handed over/);
});

test('a signal after the last result, while the workers end, fails the call: no result is handed over as the capture is removed',async t=>{
  const {closed,output,errors}=await command(t,['result-then-signal']);
  assert.deepEqual(closed,{status:143,signal:null},errors);
  assert.match(output,/^started a$/m);assert.match(output,/^started b$/m);
  assert.match(output,/^capture removed with 0 workers alive$/m);
  assert.doesNotMatch(output,/results handed over/,'the caller would read reports the command is removing');
});

test('a cancellation while the workers end after the last result fails the call',async t=>{
  const pool=standIns();let closer:CommandCloser|undefined;
  const register:CommandRegistration=(_name,owner)=>{closer=owner;return()=>{};};
  let cancelled=false;
  const create=()=>{
    const worker=pool.create(),terminate=worker.terminate.bind(worker);
    worker.terminate=()=>{
      if(!cancelled){cancelled=true;closer!.cancel!({kind:'signal',signal:'SIGTERM'});}
      return terminate();
    };
    return worker;
  };
  const run=validateCaptures({jobs:[job('a'),job('b')],pool:unbounded(2),cost:()=>1,create,register});
  cleanup(t,pool,run);
  await assert.rejects(run,/rust-inputs coverage: cancelled by SIGTERM/);
  assert.deepEqual(pool.started.sort(),['a','b'],'both captures had their results');
  assert.equal(pool.alive(),0);
});

test('beside the tests, captures start in the order they arrive, a complete one never overtaken by later followed ones, in workers below the tests\' priority',async t=>{
  const pool=standIns({hold:true});
  const session=captureSession({pool:unbounded(2),cost:entry=>entry.file==='big'?100:1,create:pool.create,beside:true});
  t.after(async()=>{await pool.stop();await session.close();});
  const results=[session.add(job('big')),session.add(followedJob('binary-2')),session.add(followedJob('binary-1'))];
  await waitFor('two captures started',()=>pool.started.length===2);
  assert.deepEqual(pool.dispatched,['big','binary-2'],'in the order they arrived: the complete capture announced first is not overtaken');
  assert.equal(pool.lowered(),2,'workers made beside the tests run below them');
  // A close reaches the worker that holds its capture; the capture ends only once released and closed.
  session.closed('binary-2',{path:'/trace/binary-2.execution.json',sha256:'a'.repeat(64),bytes:1});
  pool.release('binary-2');
  assert.equal((await results[1])?.counts.closed,1);
  await waitFor('the last followed capture started',()=>pool.started.length===3);
  assert.deepEqual(pool.dispatched,['big','binary-2','binary-1']);
  // The tests end: a followed capture still running waits for its close,
  // which the run's manifest gives; one its manifest has no receipt for is abandoned, and fails by its name.
  session.testsEnded();
  pool.release('binary-1');
  assert.deepEqual(pool.closes,['binary-2'],'the end of the tests closes nothing');
  session.closed('binary-1',null);
  await assert.rejects(results[2]!,/rust-inputs coverage of binary-1: its replay was abandoned before its receipt/);
  assert.deepEqual(pool.closes,['binary-2','binary-1 abandoned']);
  pool.drain();
  assert.equal((await results[0])?.counts.lowered,1,'a capture already running keeps its worker');
  await waitFor('workers made beside the tests retired',()=>pool.lowered()===0);
  // After the tests, a new capture runs at the tests' own priority.
  assert.equal((await session.add(job('after'))).counts.lowered,0);
  await session.close();
  assert.equal(pool.alive(),0);
  assert.equal(session.failure,undefined);
});

test('once the tests end, a followed capture that never started is left to its file: no worker reads it as followed',async t=>{
  const pool=standIns();
  // No room beside the tests: the followed capture stays queued, and its close never arrives.
  const session=captureSession({pool:{width:2,memoryBytes:1,charge:()=>1},cost:()=>1,create:pool.create,beside:true});
  t.after(async()=>{await pool.stop();await session.close();});
  const followed=session.add(followedJob('binary-37'));
  session.testsEnded();
  await assert.rejects(followed,/rust-inputs coverage of binary-37: not started beside the tests/);
  assert.deepEqual(pool.dispatched,[],'never handed to a worker as followed');
  await session.close();
  assert.equal(session.failure,undefined);
});

test('once every close is given, a followed capture still without one fails by its name and frees its worker; a closed one is validated',async t=>{
  const pool=standIns({hold:true});
  const session=captureSession({pool:unbounded(2),cost:()=>1,create:pool.create,beside:true});
  t.after(async()=>{await pool.stop();await session.close();});
  const lost=session.add(followedJob('binary-6')),closed=session.add(followedJob('binary-37'));
  await waitFor('both followed captures started',()=>pool.started.length===2);
  session.testsEnded();
  session.closed('binary-37',{path:'/trace/binary-37.execution.json',sha256:'d'.repeat(64),bytes:1});
  session.closesEnded();
  await assert.rejects(lost,/rust-inputs coverage of binary-6: its close never came: the tests have ended and their manifest has no finished receipt for it$/);
  await waitFor('the lost capture\'s worker ended',()=>pool.exited.length===1);
  pool.release('binary-37');
  assert.equal((await closed).counts.closed,1,'a capture its close reached is validated');
  const next=session.add(job('binary-0'));
  await waitFor('the next capture started on a free worker',()=>pool.started.includes('binary-0'));
  pool.release('binary-0');
  assert.equal((await next).file,'binary-0');
  await session.close();
  assert.equal(session.failure,undefined,'one capture\'s lost close is that capture\'s failure');
});

test('a session whose workers do not exit once it finishes fails by their captures\' names, within its bound',async()=>{
  // A worker that takes its capture and never ends, whatever it is told.
  class Wedged extends EventEmitter{postMessage(){}terminate(){return new Promise<number>(()=>{});}}
  const session=captureSession({pool:unbounded(2),cost:()=>1,create:()=>new Wedged() as unknown as Worker,drainMs:50});
  void session.add(job('binary-6'));
  await new Promise(resolve=>setImmediate(resolve));
  await assert.rejects(session.close(),/^Error: rust-inputs coverage: 1 workers not exited 0\.05 s after the session finished: binary-6$/);
});

test('a close that arrives before its capture starts is handed over with it; a second close, or one for no followed capture, is ignored',async t=>{
  const pool=standIns();
  const session=captureSession({pool:unbounded(1),cost:()=>1,create:pool.create,beside:true});
  t.after(async()=>{await pool.stop();await session.close();});
  const first=session.add(followedJob('binary-1'));
  const second=session.add(followedJob('binary-2'));
  session.closed('binary-2',{path:'/trace/binary-2.execution.json',sha256:'b'.repeat(64),bytes:1});
  session.closed('binary-2',null);
  session.closed('cargo.raw.gz',null);
  session.closed('binary-1',{path:'/trace/binary-1.execution.json',sha256:'c'.repeat(64),bytes:1});
  assert.equal((await first).counts.closed,1);
  assert.equal((await second).counts.closed,1,'the first close of a capture is its close');
  assert.equal(session.added('binary-2')?.closed?.sha256,'b'.repeat(64));
  await session.close();
});

test('beside the tests, a capture waits while what the step holds leaves it no room, then starts; alone after them, any capture runs',async t=>{
  const pool=standIns();let held=100,looked=0,lookedAgain!:()=>void;
  const again=new Promise<void>(resolve=>{lookedAgain=resolve;});
  // The step's charge sits at its envelope: nothing starts beside the tests,
  // not even a capture alone, until the charge falls.
  const charge=()=>{if(++looked===2)lookedAgain();return held;};
  const session=captureSession({pool:{width:4,memoryBytes:100,charge},cost:()=>10,create:pool.create,beside:true});
  t.after(async()=>{await pool.stop();await session.close();});
  const waiting=session.add(job('waits'));
  // The session reads the charge only to look for room: a second reading is its retry.
  await again;
  assert.deepEqual(pool.dispatched,[],'no room within the forecast: the capture waits, and looks again');
  held=90;
  assert.equal((await waiting).file,'waits');
  // After the tests nothing else is in flight: a capture runs alone, whatever the charge.
  held=1000;
  session.testsEnded();
  assert.equal((await session.add(job('alone'))).file,'alone');
  await session.close();
  assert.equal(session.failure,undefined);
});

test('the width is the step\'s slots',()=>{
  assert.equal(captureWidth({NTS_GATE_JOBS:'6'}),6);
  assert.equal(captureWidth({}),1,'a run the gate did not size is one worker wide');
  assert.throws(()=>captureWidth({NTS_GATE_JOBS:'0'}),/positive integer/);
});

test('the pool stays within the forecast its step was admitted with, counting what the step holds now',()=>{
  const charge=()=>1000;
  assert.deepEqual(capturePool({NTS_GATE_STEP_MEMORY_BYTES:'8000',NTS_GATE_STEP_FORECAST_BYTES:'4000',NTS_GATE_JOBS:'4'},charge),{width:4,memoryBytes:4000,charge});
  assert.deepEqual(capturePool({NTS_GATE_STEP_MEMORY_BYTES:'8000',NTS_GATE_STEP_FORECAST_BYTES:'9000',NTS_GATE_JOBS:'4'},charge),{width:4,memoryBytes:8000,charge},
    'never past the runaway bound');
  assert.deepEqual(capturePool({NTS_GATE_STEP_MEMORY_BYTES:'8000',NTS_GATE_JOBS:'4'},charge),{width:4,memoryBytes:8000/RUNAWAY_FACTOR,charge},
    'admitted with no forecast: the runaway bound\'s share of it');
  assert.throws(()=>capturePool({NTS_GATE_STEP_MEMORY_BYTES:'many',NTS_GATE_JOBS:'4'},charge),/NTS_GATE_STEP_MEMORY_BYTES must be a positive byte count/);
  assert.throws(()=>capturePool({NTS_GATE_STEP_MEMORY_BYTES:'8000',NTS_GATE_STEP_FORECAST_BYTES:'0',NTS_GATE_JOBS:'4'},charge),/NTS_GATE_STEP_FORECAST_BYTES must be a positive byte count/);
  assert.deepEqual(capturePool({NTS_GATE_JOBS:'4'},charge),{width:1,memoryBytes:0},'with no bound to stay inside, one worker at a time');
});

test('a tree that never measured the step stays within the peak its line borrowed, not within the unmeasured bound\'s share',async t=>{
  // Tree 3 had no rust-inputs peak: the line admitted the step at 8.87 GB
  // from the full check's history, while run.mjs bounds a step the tree never
  // measured at half the machine.
  const GB=1e9,capacity=31.16*GB,borrowed=8.87*GB;
  const own:CostHistory={steps:new Map(),jobs:new Map()};
  const fullCheck:CostHistory={steps:new Map([['rust-inputs',{memory:{unit:'step',peaks:[borrowed]}}]]),jobs:new Map()};
  const admitted=admissionPeaks(own,[{file:'full-check',history:fullCheck}]).step('rust-inputs',{unit:'step'});
  assert.deepEqual(admitted,{peak:borrowed,borrowed:['full-check']});
  const bound=runawayBound(stepForecast(own,'rust-inputs',{unit:'step'}),capacity);
  assert.ok(bound/RUNAWAY_FACTOR<borrowed,'the bound\'s share is below the admitted forecast');
  // The step holds 7.4 GB as its replays run; a capture is expected to hold 600 MB.
  const env={NTS_GATE_STEP_MEMORY_BYTES:String(bound),NTS_GATE_STEP_FORECAST_BYTES:String(admitted!.peak),NTS_GATE_JOBS:'8'};
  const held=()=>7.4*GB;
  const pool=standIns({hold:true});
  // The session looks for room as the capture arrives: one that fits is
  // handed to its worker at that first look, one that does not waits.
  let firstLook!:()=>void;
  const first=new Promise<void>(resolve=>{firstLook=resolve;});
  const session=captureSession({pool:capturePool(env,()=>{firstLook();return held();}),cost:()=>600e6,create:pool.create,beside:true});
  t.after(async()=>{await pool.stop();await session.close();});
  const followed=session.add(followedJob('binary-37'));
  await first;
  assert.deepEqual(pool.dispatched,['binary-37'],'within the forecast it was admitted with, the capture starts at the first look');
  await waitFor('the capture started beside the tests',()=>pool.started.length===1);
  // The control: the same charge within the bound's share leaves no room.
  let looked=0,lookedAgain!:()=>void;
  const again=new Promise<void>(resolve=>{lookedAgain=resolve;});
  const unforecast=captureSession({pool:capturePool({...env,NTS_GATE_STEP_FORECAST_BYTES:undefined},()=>{if(++looked===2)lookedAgain();return held();}),
    cost:()=>600e6,create:pool.create,beside:true});
  t.after(()=>unforecast.close());
  const waiting=unforecast.add(followedJob('binary-6'));
  await again;
  assert.deepEqual(pool.dispatched,['binary-37'],'within the bound\'s share, the capture waits for room');
  unforecast.testsEnded();
  await assert.rejects(waiting,/not started beside the tests/);
  session.closed('binary-37',null);pool.release('binary-37');
  await assert.rejects(followed,/abandoned/);
});

test('a capture\'s expected cost grows with its raw observation from the worker\'s own',()=>{
  assert.equal(captureCost(0),WORKER_BASE_BYTES);
  assert.ok(captureCost(2**30)>captureCost(2**20),'a larger capture expects more');
  // The largest measured worker heap, 417 MB for a 1065 MB raw, is within its cost.
  assert.ok(captureCost(1065e6)>417e6);
});
