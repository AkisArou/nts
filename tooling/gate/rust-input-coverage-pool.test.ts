import assert from 'node:assert/strict';
import {spawn} from 'node:child_process';
import {test} from 'node:test';
import {fileURLToPath} from 'node:url';
import {validateCaptures,captureWidth,capturePool,captureCost,WORKER_BASE_BYTES,type CaptureJob,type CommandRegistration} from './rust-input-coverage-pool.ts';
import {standIns,standInJob as job} from './rust-input-coverage-pool-fixture.ts';
import {RUNAWAY_FACTOR} from './step-scheduling.ts';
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

test('the width is the step\'s slots',()=>{
  assert.equal(captureWidth({NTS_GATE_JOBS:'6'}),6);
  assert.equal(captureWidth({}),1,'a run the gate did not size is one worker wide');
  assert.throws(()=>captureWidth({NTS_GATE_JOBS:'0'}),/positive integer/);
});

test('the pool expects no more than the step\'s forecast less what its process holds',()=>{
  // The step's bound is RUNAWAY_FACTOR times its forecast.
  assert.deepEqual(capturePool({NTS_GATE_STEP_MEMORY_BYTES:'8000',NTS_GATE_JOBS:'4'},1000),{width:4,memoryBytes:8000/RUNAWAY_FACTOR-1000});
  assert.deepEqual(capturePool({NTS_GATE_STEP_MEMORY_BYTES:'8000',NTS_GATE_JOBS:'4'},8000),{width:4,memoryBytes:0},'past it, each capture runs alone');
  assert.throws(()=>capturePool({NTS_GATE_STEP_MEMORY_BYTES:'many',NTS_GATE_JOBS:'4'},0),/positive byte count/);
  assert.deepEqual(capturePool({NTS_GATE_JOBS:'4'},0),{width:1,memoryBytes:0},'with no forecast to stay inside, one worker');
});

test('a capture\'s expected cost grows with its raw observation from the worker\'s own',()=>{
  assert.equal(captureCost(0),WORKER_BASE_BYTES);
  assert.ok(captureCost(2**30)>captureCost(2**20),'a larger capture expects more');
  // The largest measured worker heap, 417 MB for a 1065 MB raw, is within its cost.
  assert.ok(captureCost(1065e6)>417e6);
});
