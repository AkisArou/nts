// The rust-inputs coverage phase validates every capture of a traced run
// (#1773). Each capture is independent, and its validation is mostly decoding
// its trace, so this pool validates them in worker threads: as wide as the
// step's slots, and never more expected memory in flight than the step's
// forecast leaves room for.
//
// It is a session, because captures arrive over time (#1807). A capture whose
// test binary is still running is followed: its worker validates it while its
// observer writes it, so its validation ends about when its binary does, and
// none waits for the slowest binary to finish. A capture that is complete
// (Cargo's, once its doctests have run, or any capture once the tests end) is
// validated from its file. Followed captures start in the order they arrive,
// ahead of complete ones, which start largest first.
//
// The parent computes the declared targets once and sends each capture only
// the targets its validation can ask for. Each worker writes its capture's own
// report. A capture's result, or the failure that names it, is its own: a
// worker's error, crash or kill, or one that cannot start, fails only that
// capture, and the caller decides (validateCaptures fails its whole call; the
// rust-inputs step validates a failed followed capture again from its file).
// A cancellation fails every capture. Every worker has exited when close()
// returns, before the command that owns the session removes what they read; a
// cancellation that arrives until the last exit is the session's failure.
import {Worker} from 'node:worker_threads';
import type {CaptureArtifact} from './file-input-observer.ts';
import type {RuntimeTargetInputs,RustInputCapture} from './rust-input-validation.ts';
import {RUNAWAY_FACTOR} from './step-scheduling.ts';
import {hostObservations} from './host-observations.ts';
import {toolingSlice} from './tooling-slice.ts';
import type {CommandCloser} from '../differential/command-entry/main.ts';

const SOURCE=new URL('./rust-input-coverage-worker.ts',import.meta.url);

type Receipt=CaptureArtifact&{path:string};
/** One capture, with the declared targets its validation can ask for and the
 * receipts that bind it: its replay's prepared receipt and, once its binary
 * has closed, its finished one. A `follow` capture is still being written; its
 * finished receipt arrives by closed(). */
export type CaptureJob={file:string;capture:RustInputCapture;output:string;targets:ReadonlyMap<string,RuntimeTargetInputs>;
  prepared?:Receipt;execution?:Receipt;follow?:true};
/** A capture's result, with the most its worker's heap held while validating it. */
export type CaptureValidation={file:string;repositoryCoverage:string;counts:Record<string,number>;peakBytes:number};
type WorkerFailure={file:string;error:{message:string;stack:string;code:string|null}};
export type WorkerReply={started:string}|CaptureValidation|WorkerFailure;
/** What a worker is sent: a capture, or the close of a capture it follows,
 * with its finished receipt, or null when its replay was abandoned. */
export type WorkerMessage=CaptureJob|{closed:string;execution:Receipt|null};
/** A worker made beside the tests runs below their CPU priority. */
export type WorkerData={lowered:boolean};

/**
 * How wide the pool runs and how much memory may be held. Without `charge`,
 * `memoryBytes` is what the captures in flight may expect to hold. With it,
 * `memoryBytes` is the step's own forecast, and `charge` what the step holds
 * now, its tests and this process included: a capture starts only while what
 * the step holds and every capture in flight is expected to take leave it
 * room within the forecast.
 */
export type CapturePool={width:number;memoryBytes:number;charge?:()=>number};

// What a capture's validation holds is measured (#1773, the a0405ca0 wide
// trace at width 8): each worker's heap peaked at 31-110 MB for small captures
// and at 417 MB for the largest working set (tooling/differential's 1.07 GB
// raw); eight at once added 2.0 GB to the process. The cost below exceeds
// every capture's measured heap and their sum, with the worker's own isolate.
/** A worker's own cost: its isolate, modules and the fixed part of a capture. */
export const WORKER_BASE_BYTES=128*2**20;
/** What validating one capture holds beyond that, per byte of its compressed
 * raw observation. */
export const BYTES_PER_RAW_BYTE=0.5;
/** How much a worker made beside the tests lowers its CPU priority. */
export const BESIDE_TESTS_NICENESS=10;
/** How often a capture waiting for room beside the tests looks again. */
const ROOM_INTERVAL_MS=1000;
/** How long a finished session's workers have to exit once told to. */
export const SESSION_DRAIN_MS=30_000;

/** The step's own width: the slots the gate gave it. A run the gate did not
 * size, such as one by hand, is one worker wide. */
export function captureWidth(env:NodeJS.ProcessEnv=process.env):number{
  const width=Number(env.NTS_GATE_JOBS??1);
  if(!Number.isSafeInteger(width)||width<1)throw Error('rust-inputs coverage: NTS_GATE_JOBS must be a positive integer, got '+env.NTS_GATE_JOBS);
  return width;
}

/**
 * What the step holds now: the charge of its slice, which holds this process,
 * its tests and every process they start (NTS_TOOLING_SLICE names it). A step
 * run outside a tooling slice is this process alone.
 */
export function stepCharge(env:NodeJS.ProcessEnv=process.env):()=>number{
  const slice=toolingSlice(env);
  if(slice===undefined)return ()=>process.memoryUsage.rss();
  const host=hostObservations(env),parts=host.ownCgroup().split('/'),at=parts.lastIndexOf(slice);
  if(at<0)throw Error('rust-inputs coverage: this process is outside its step\'s slice '+slice);
  const group=parts.slice(0,at+1).join('/');
  return ()=>host.cgroupCharge(group);
}

/**
 * The pool a gate step's coverage runs: as wide as its slots, within the
 * forecast peak the runner admitted the step with, so the coverage phase moves
 * neither the step's runaway bound nor the line's forecast, whether it runs
 * beside the tests or after them. NTS_GATE_STEP_FORECAST_BYTES is that
 * forecast: the tree's own peak, else one borrowed from another tree's
 * history (run.mjs, step-scheduling.ts's `admissionPeaks`), within the
 * runaway bound NTS_GATE_STEP_MEMORY_BYTES. A step no history has measured is
 * admitted with no forecast: its pool stays within the runaway bound's own
 * share of it, the bound over RUNAWAY_FACTOR. Without a bound, as by hand,
 * there is nothing to stay inside: the pool is one worker.
 */
export function capturePool(env:NodeJS.ProcessEnv=process.env,charge?:()=>number):CapturePool{
  const bound=env.NTS_GATE_STEP_MEMORY_BYTES,forecast=env.NTS_GATE_STEP_FORECAST_BYTES;
  if(bound===undefined)return {width:1,memoryBytes:0};
  const bytes=(name:string,value:string)=>{
    const read=Number(value);
    if(!Number.isFinite(read)||read<=0)throw Error('rust-inputs coverage: '+name+' must be a positive byte count, got '+value);
    return read;
  };
  const runaway=bytes('NTS_GATE_STEP_MEMORY_BYTES',bound);
  const envelope=forecast===undefined?runaway/RUNAWAY_FACTOR:Math.min(bytes('NTS_GATE_STEP_FORECAST_BYTES',forecast),runaway);
  return {width:captureWidth(env),memoryBytes:envelope,charge:charge??stepCharge(env)};
}

/** What one capture is expected to hold while it is validated. */
export function captureCost(rawBytes:number):number{
  return WORKER_BASE_BYTES+BYTES_PER_RAW_BYTE*rawBytes;
}

class CaptureFailure extends Error{
  code?:string;
  constructor(file:string,message:string,options?:{cause?:unknown;code?:string|null}){
    super('rust-inputs coverage of '+file+': '+message,options?.cause===undefined?undefined:{cause:options.cause});
    if(options?.code)this.code=options.code;
  }
}
const asError=(error:unknown)=>error instanceof Error?error:Error(String(error));
const codeOf=(error:Error)=>(error as NodeJS.ErrnoException).code??null;

/** Lends the pool's drain to the command that owns the call: a signal or
 * failure of that command cancels the pool, and its drain waits for every
 * worker to exit before the command's earlier resources, such as the
 * captures the workers read and the reports they write, are removed. */
export type CommandRegistration=(name:string,closer:CommandCloser)=>()=>void;

/** A capture added to a session, as the caller can ask for it again. */
export type SessionCapture={job:CaptureJob;result:Promise<CaptureValidation>;
  /** A followed capture's finished receipt once its binary closed (null: abandoned). */
  closed?:Receipt|null};

export type CaptureSession={
  /** Validate a capture; its result, or the failure naming it. */
  add(job:CaptureJob):Promise<CaptureValidation>;
  /** A followed capture's binary closed, with its finished receipt, or null when its replay was abandoned. */
  closed(file:string,execution:Receipt|null):void;
  /** The tests have ended: nothing runs beside them any more. A followed
   * capture not started yet is left to be validated from its file: its
   * result is a failure that says so, and following it now would read its
   * raw only to wait for a close. One still followed without a close waits
   * for it: the run's manifest has its finished receipt (coverageOfCaptures). */
  testsEnded():void;
  /** Every close that will come has been given: the run's manifest gives
   * the finished receipt of each capture it has. A followed capture still
   * without one fails now, by its name: nothing writes it on or closes it,
   * and its worker is ended. */
  closesEnded():void;
  /** The capture most recently added under this file name. */
  added(file:string):SessionCapture|undefined;
  /** End every worker; resolves once all have exited. Workers not exited
   * within the session's drain bound fail it, named by their captures. */
  close():Promise<void>;
  /** A cancellation, or what failed the session itself rather than one capture. */
  readonly failure:Error|undefined;
};

type Entry=SessionCapture&{index:number;resolve:(value:CaptureValidation)=>void;reject:(error:Error)=>void;settled:boolean;worker?:Worker};

/**
 * A session validating captures as they are added. `cost` is each capture's
 * expected memory, asked again while it runs (a followed capture's grows). A
 * capture starts only while the pool leaves it room, or when nothing else is
 * in flight once nothing runs beside the tests (`beside` until testsEnded()).
 * `create` makes a worker (tests supply their own), in `env` when given;
 * `register` lends the drain to the owning command (production passes
 * registerCommandCloser).
 */
export function captureSession(options:{pool:CapturePool;cost:(job:CaptureJob)=>number;create?:(beside:boolean)=>Worker;
  signal?:AbortSignal;register?:CommandRegistration;beside?:boolean;env?:NodeJS.ProcessEnv;drainMs?:number}):CaptureSession{
  const {pool}=options;
  if(!Number.isSafeInteger(pool.width)||pool.width<1)throw Error('rust-inputs coverage: the pool needs a positive width');
  const create=options.create??((beside:boolean)=>new Worker(SOURCE,{workerData:{lowered:beside} satisfies WorkerData,...(options.env?{env:options.env}:{})}));
  const charge=pool.charge??(()=>0);
  const entries:Entry[]=[],byFile=new Map<string,Entry>(),queue:Entry[]=[];
  const workers=new Set<Worker>(),idle:Worker[]=[],running=new Map<Worker,Entry>(),lowered=new Set<Worker>(),retiring=new Set<Worker>(),exits:Promise<void>[]=[];
  let beside=options.beside??false,stopping=false,failure:Error|undefined,scheduled=false,retry:NodeJS.Timeout|undefined;
  const settle=(entry:Entry,outcome:{value:CaptureValidation}|{error:Error})=>{
    if(entry.settled)return;
    entry.settled=true;
    const at=queue.indexOf(entry);if(at>=0)queue.splice(at,1);
    if('value' in outcome)entry.resolve(outcome.value);else entry.reject(outcome.error);
  };
  const named=(entry:Entry,message:string,cause:Error)=>new CaptureFailure(entry.job.file,message+': '+cause.message,{cause,code:codeOf(cause)});
  const fatal=(error:Error)=>{
    if(failure)return;
    failure=error;
    for(const entry of entries)settle(entry,{error});
  };
  const retire=(worker:Worker)=>{retiring.add(worker);void worker.terminate();};
  // A worker that finished a capture takes the next, unless it was made
  // beside tests that have since ended: then its priority is no longer due.
  const free=(worker:Worker)=>{
    running.delete(worker);
    if(lowered.has(worker)&&!beside||stopping)retire(worker);else idle.push(worker);
    schedule();
  };
  const spawn=(entry:Entry):Worker|undefined=>{
    let worker:Worker;
    try{worker=create(beside);}
    catch(error){settle(entry,{error:named(entry,'its worker could not start',asError(error))});return undefined;}
    workers.add(worker);if(beside)lowered.add(worker);
    // A worker that ends holding a capture fails that capture; one that ends
    // idle, unasked, fails the session.
    exits.push(new Promise(resolve=>worker.once('exit',code=>{
      workers.delete(worker);lowered.delete(worker);
      const at=idle.indexOf(worker);if(at>=0)idle.splice(at,1);
      const held=running.get(worker);
      if(held){running.delete(worker);settle(held,{error:new CaptureFailure(held.job.file,'its worker exited '+code+' before its result')});schedule();}
      else if(!stopping&&!retiring.delete(worker))fatal(Error('rust-inputs coverage: an idle worker exited '+code));
      resolve();
    })));
    worker.on('error',(error:unknown)=>{
      const held=running.get(worker),cause=asError(error);
      if(held)settle(held,{error:named(held,'its worker failed',cause)});
      else fatal(Error('rust-inputs coverage: an idle worker failed: '+cause.message,{cause}));
    });
    worker.on('message',(reply:WorkerReply)=>{
      const held=running.get(worker);
      if(!held||held.settled)return;
      if(('started' in reply?reply.started:reply.file)!==held.job.file){
        fatal(Error('rust-inputs coverage: a worker replied for a capture it was not given'));return;
      }
      if('started' in reply)return;
      if('error' in reply){
        const cause=Object.assign(Error(reply.error.message),{stack:reply.error.stack},reply.error.code?{code:reply.error.code}:{});
        settle(held,{error:new CaptureFailure(reply.file,reply.error.message,{cause,code:reply.error.code})});
      }
      else settle(held,{value:reply});
      free(worker);
    });
    return worker;
  };
  // Beside the tests, captures start in the order they arrived, within the
  // room for them: a complete capture announced before a replay opens is never
  // overtaken by it. After the tests, complete ones start largest first: the
  // longest capture bounds the phase.
  const next=()=>beside?queue[0]:queue.reduce<Entry|undefined>((best,entry)=>{
    if(!best)return entry;
    const difference=options.cost(entry.job)-options.cost(best.job);
    return difference>0||difference===0&&entry.job.file<best.job.file?entry:best;
  },undefined);
  const fits=(entry:Entry)=>{
    if(!running.size&&!beside)return true;
    let expected=charge()+options.cost(entry.job);
    for(const held of running.values())expected+=options.cost(held.job);
    return expected<=pool.memoryBytes;
  };
  // Never throws: whatever stops a capture from starting fails it by its name.
  const dispatch=()=>{
    scheduled=false;
    if(retry){clearTimeout(retry);retry=undefined;}
    try{
      while(!failure&&!stopping&&queue.length){
        const entry=next()!;
        if(!fits(entry)){
          // What the step holds changes without an event here.
          retry=setTimeout(dispatch,ROOM_INTERVAL_MS);retry.unref();return;
        }
        const worker=idle.pop()??(workers.size-retiring.size<pool.width?spawn(entry):undefined);
        if(entry.settled)continue;
        if(!worker)return;
        queue.splice(queue.indexOf(entry),1);running.set(worker,entry);entry.worker=worker;
        try{
          worker.postMessage(entry.job satisfies WorkerMessage);
          if(entry.closed!==undefined)worker.postMessage({closed:entry.job.file,execution:entry.closed} satisfies WorkerMessage);
        }
        catch(error){running.delete(worker);settle(entry,{error:named(entry,'it could not be sent to its worker',asError(error))});retire(worker);}
      }
    }
    catch(error){fatal(asError(error));}
  };
  // Captures added together start in their order, not the first alone.
  const schedule=()=>{if(!scheduled){scheduled=true;queueMicrotask(dispatch);}};
  const close=async()=>{
    stopping=true;
    if(retry){clearTimeout(retry);retry=undefined;}
    for(const entry of [...queue])settle(entry,{error:failure??Error('rust-inputs coverage: the session closed before '+entry.job.file+' started')});
    const held=new Map([...running].map(([worker,entry])=>[worker,entry.job.file]));
    for(const worker of workers)void worker.terminate();
    const drainMs=options.drainMs??SESSION_DRAIN_MS;
    let timer:NodeJS.Timeout|undefined;
    const late=new Promise<'late'>(resolve=>{timer=setTimeout(resolve,drainMs,'late');});
    try{if(await Promise.race([Promise.all(exits),late])!=='late')return;}
    finally{clearTimeout(timer);}
    const left=[...workers].map(worker=>held.get(worker)??'idle');
    throw Error(`rust-inputs coverage: ${left.length} workers not exited ${drainMs/1000} s after the session finished: ${left.join(', ')}`);
  };
  const closedCapture=(file:string,execution:Receipt|null)=>{
    const entry=byFile.get(file);
    if(!entry?.job.follow||entry.closed!==undefined)return;
    entry.closed=execution;
    if(entry.worker&&running.get(entry.worker)===entry){
      try{entry.worker.postMessage({closed:file,execution} satisfies WorkerMessage);}
      catch(error){settle(entry,{error:named(entry,'its close could not be sent to its worker',asError(error))});}
    }
  };
  let closing:Promise<void>|undefined;
  const abort=()=>fatal(options.signal?.reason instanceof Error?options.signal.reason:Error('rust-inputs coverage: cancelled'));
  const release=options.register?.('rust-inputs coverage workers',{
    cancel:reason=>fatal(Error('rust-inputs coverage: cancelled by '+(reason.kind==='signal'?reason.signal:'the command\'s failure'))),
    close,
  });
  if(options.signal?.aborted)abort();
  options.signal?.addEventListener('abort',abort,{once:true});
  return {
    add(job){
      const active=byFile.get(job.file);
      if(active&&!active.settled)throw Error('rust-inputs coverage: two captures share a file name: '+job.file);
      let resolve!:Entry['resolve'],reject!:Entry['reject'];
      const result=new Promise<CaptureValidation>((done,fail)=>{resolve=done;reject=fail;});
      // The caller may leave a failed capture unawaited (validateCaptures's
      // first failure ends its wait): never an unhandled rejection.
      result.catch(()=>{});
      const entry:Entry={job,result,index:entries.length,resolve,reject,settled:false};
      entries.push(entry);byFile.set(job.file,entry);
      if(failure)settle(entry,{error:failure});
      else if(stopping)settle(entry,{error:Error('rust-inputs coverage: the session closed before '+job.file+' started')});
      else{queue.push(entry);schedule();}
      return result;
    },
    closed:closedCapture,
    testsEnded(){
      beside=false;
      for(const entry of [...queue])if(entry.job.follow)settle(entry,{error:new CaptureFailure(entry.job.file,'not started beside the tests')});
      for(const worker of [...idle])if(lowered.has(worker)){idle.splice(idle.indexOf(worker),1);retire(worker);}
      schedule();
    },
    closesEnded(){
      for(const entry of entries){
        if(entry.settled||!entry.job.follow||entry.closed!==undefined)continue;
        const worker=entry.worker&&running.get(entry.worker)===entry?entry.worker:undefined;
        settle(entry,{error:new CaptureFailure(entry.job.file,'its close never came: the tests have ended and their manifest has no finished receipt for it')});
        if(worker){running.delete(worker);retire(worker);}
      }
      schedule();
    },
    added:file=>byFile.get(file),
    close(){
      closing??=close().finally(()=>{options.signal?.removeEventListener('abort',abort);release?.();});
      return closing;
    },
    get failure(){return failure;},
  };
}

/**
 * Validate `jobs` at once and return each result in the jobs' own order. The
 * first capture that fails fails the call by its name. The results are
 * handed over only once every worker has exited with no cancellation
 * meanwhile: a signal while they end means the owner is removing the captures
 * and reports the results name.
 */
export async function validateCaptures(options:{jobs:readonly CaptureJob[];pool:CapturePool;cost:(job:CaptureJob)=>number;
  create?:()=>Worker;signal?:AbortSignal;register?:CommandRegistration}):Promise<CaptureValidation[]>{
  const {jobs}=options;
  if(new Set(jobs.map(job=>job.file)).size!==jobs.length)throw Error('rust-inputs coverage: two captures share a file name');
  const create=options.create;
  const session=captureSession({pool:options.pool,cost:options.cost,...(create?{create:()=>create()}:{}),
    ...(options.signal?{signal:options.signal}:{}),...(options.register?{register:options.register}:{})});
  try{
    const results=await Promise.all(jobs.map(job=>session.add(job)));
    await session.close();
    if(session.failure)throw session.failure;
    return results;
  }
  finally{await session.close();}
}
