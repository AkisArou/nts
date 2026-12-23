// The rust-inputs coverage phase validates every capture of a traced run
// (#1773). Each capture is independent, and its validation is mostly decoding
// its trace, so one process doing them in turn left the step's slots idle for
// most of an hour while the step ran into its bound. This pool validates them
// in worker threads instead: as wide as the step's slots, largest capture
// first, and never more expected memory in flight than the step's budget.
//
// The parent computes the declared targets once and sends each capture only
// the targets its validation can ask for. Each worker writes its capture's own
// report, as the serial loop did. The call returns every capture's result in
// the caller's order once all are validated, so what the caller derives from
// them is the serial run's, byte for byte. A worker's error, crash or kill, or
// one that cannot start, fails the whole call naming its capture, never a
// shorter coverage. Every worker has exited before the call returns or
// throws, and before the command that owns the call removes what they read;
// a cancellation that arrives until the last exit fails the call too.
import {Worker} from 'node:worker_threads';
import type {CaptureArtifact} from './file-input-observer.ts';
import type {RustInputCapture} from './rust-input-authentication.ts';
import type {RuntimeTargetInputs} from './rust-input-validation.ts';
import {RUNAWAY_FACTOR} from './step-scheduling.ts';
import type {CommandCloser} from '../differential/command-entry/main.ts';

const SOURCE=new URL('./rust-input-coverage-worker.ts',import.meta.url);

/** One capture, with the declared targets its validation can ask for. */
export type CaptureJob={file:string;capture:RustInputCapture;output:string;targets:ReadonlyMap<string,RuntimeTargetInputs>;execution?:CaptureArtifact&{path:string}};
export type CaptureValidation={file:string;repositoryCoverage:string;counts:Record<string,number>};
type WorkerFailure={file:string;error:{message:string;stack:string;code:string|null}};
export type WorkerReply={started:string}|CaptureValidation|WorkerFailure;

/** How wide the pool runs and how much memory its captures may expect to
 * hold at once. */
export type CapturePool={width:number;memoryBytes:number};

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

/** The step's own width: the slots the gate gave it. A run the gate did not
 * size, such as one by hand, is one worker wide. */
export function captureWidth(env:NodeJS.ProcessEnv=process.env):number{
  const width=Number(env.NTS_GATE_JOBS??1);
  if(!Number.isSafeInteger(width)||width<1)throw Error('rust-inputs coverage: NTS_GATE_JOBS must be a positive integer, got '+env.NTS_GATE_JOBS);
  return width;
}

/**
 * The pool a gate step's coverage runs: as wide as its slots, and expecting
 * no more memory than the step's forecast peak less what the step's process
 * already holds, so the coverage phase moves neither the step's runaway
 * bound nor the line's forecast. NTS_GATE_STEP_MEMORY_BYTES is that bound,
 * RUNAWAY_FACTOR times the forecast (run.mjs). Without it, as by hand, there
 * is no forecast to stay inside: the pool is one worker.
 */
export function capturePool(env:NodeJS.ProcessEnv=process.env,held=process.memoryUsage.rss()):CapturePool{
  const bound=env.NTS_GATE_STEP_MEMORY_BYTES;
  if(bound===undefined)return {width:1,memoryBytes:0};
  const envelope=Number(bound)/RUNAWAY_FACTOR;
  if(!Number.isFinite(envelope)||envelope<=0)throw Error('rust-inputs coverage: NTS_GATE_STEP_MEMORY_BYTES must be a positive byte count, got '+bound);
  return {width:captureWidth(env),memoryBytes:Math.max(0,envelope-held)};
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

/**
 * Validate `jobs` at once and return each result in the jobs' own order.
 * `cost` is each job's expected memory: a job starts only while the costs in
 * flight leave it room, or when nothing else is in flight. `create` makes a
 * worker (tests supply their own); `register` lends the drain to the owning
 * command (production passes registerCommandCloser).
 */
export async function validateCaptures(options:{jobs:readonly CaptureJob[];pool:CapturePool;cost:(job:CaptureJob)=>number;
  create?:()=>Worker;signal?:AbortSignal;register?:CommandRegistration}):Promise<CaptureValidation[]>{
  const {jobs,pool}=options;
  if(!Number.isSafeInteger(pool.width)||pool.width<1)throw Error('rust-inputs coverage: the pool needs a positive width');
  if(new Set(jobs.map(job=>job.file)).size!==jobs.length)throw Error('rust-inputs coverage: two captures share a file name');
  const create=options.create??(()=>new Worker(SOURCE));
  const costs=jobs.map(job=>options.cost(job));
  // Largest first: the longest capture bounds the phase.
  const order=jobs.map((_,index)=>index).sort((a,b)=>costs[b]!-costs[a]!||(jobs[a]!.file<jobs[b]!.file?-1:1));
  const results:(CaptureValidation|undefined)[]=jobs.map(()=>undefined);
  const workers=new Set<Worker>(),idle:Worker[]=[],running=new Map<Worker,number>(),exits:Promise<void>[]=[];
  let next=0,inFlight=0,validated=0,stopping=false,failure:Error|undefined;
  let settle!:(error?:Error)=>void;
  const validatedAll=new Promise<void>((resolve,reject)=>{settle=error=>error?reject(error):resolve();});
  // Awaited below; a failure after the caller has left is never unhandled.
  validatedAll.catch(()=>{});
  const fail=(error:Error)=>{if(!failure){failure=error;settle(error);}};
  const named=(index:number,message:string,cause:Error)=>new CaptureFailure(jobs[index]!.file,message+': '+cause.message,{cause,code:codeOf(cause)});
  const abort=()=>fail(options.signal?.reason instanceof Error?options.signal.reason:Error('rust-inputs coverage: cancelled'));
  const stop=async()=>{
    stopping=true;
    for(const worker of workers)void worker.terminate();
    await Promise.all(exits);
  };
  const spawn=(index:number):Worker|undefined=>{
    let worker:Worker;
    try{worker=create();}
    catch(error){fail(named(index,'its worker could not start',asError(error)));return undefined;}
    workers.add(worker);
    // A worker that ends holding a capture, or before it was asked to, fails
    // the run: its capture would otherwise go unvalidated.
    exits.push(new Promise(resolve=>worker.once('exit',code=>{
      workers.delete(worker);
      const held=running.get(worker);
      if(held!==undefined)fail(new CaptureFailure(jobs[held]!.file,'its worker exited '+code+' before its result'));
      else if(!stopping)fail(Error('rust-inputs coverage: an idle worker exited '+code));
      resolve();
    })));
    worker.on('error',(error:unknown)=>{
      const held=running.get(worker),cause=asError(error);
      fail(held===undefined?Error('rust-inputs coverage: an idle worker failed: '+cause.message,{cause}):named(held,'its worker failed',cause));
    });
    worker.on('message',(reply:WorkerReply)=>{
      if(failure)return;
      const held=running.get(worker),file=held===undefined?undefined:jobs[held]!.file;
      if(held===undefined||('started' in reply?reply.started:reply.file)!==file){
        fail(Error('rust-inputs coverage: a worker replied for a capture it was not given'));return;
      }
      if('started' in reply)return;
      running.delete(worker);inFlight-=costs[held]!;
      if('error' in reply){
        const cause=Object.assign(Error(reply.error.message),{stack:reply.error.stack},reply.error.code?{code:reply.error.code}:{});
        fail(new CaptureFailure(reply.file,reply.error.message,{cause,code:reply.error.code}));return;
      }
      results[held]=reply;idle.push(worker);
      if(++validated===jobs.length)settle();else dispatch();
    });
    return worker;
  };
  // Never throws: whatever stops a capture from starting fails the call by its name.
  const dispatch=()=>{
    while(!failure&&next<order.length){
      const index=order[next]!;
      if(running.size&&inFlight+costs[index]!>pool.memoryBytes)return;
      const worker=idle.pop()??(workers.size<pool.width?spawn(index):undefined);
      if(!worker)return;
      next++;running.set(worker,index);inFlight+=costs[index]!;
      try{worker.postMessage(jobs[index]);}
      catch(error){fail(named(index,'it could not be sent to its worker',asError(error)));return;}
    }
  };
  const release=options.register?.('rust-inputs coverage workers',{
    cancel:reason=>fail(Error('rust-inputs coverage: cancelled by '+(reason.kind==='signal'?reason.signal:'the command\'s failure'))),
    close:stop,
  });
  if(options.signal?.aborted)abort();
  options.signal?.addEventListener('abort',abort,{once:true});
  try{
    if(!jobs.length)settle();
    else dispatch();
    await validatedAll;
    // The results are handed over only once every worker has exited with no
    // cancellation meanwhile: a signal while they end means the owner is
    // removing the captures and reports the results name.
    await stop();
    if(failure)throw failure;
    return results as CaptureValidation[];
  }
  finally{
    options.signal?.removeEventListener('abort',abort);
    await stop();
    release?.();
  }
}
