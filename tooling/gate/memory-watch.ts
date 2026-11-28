// The watcher of a job's memory peak (memory-ledger.ts's `reserveJob` and
// `watchPeak`). Every WATCH_MS it reads what the reservation's measure holds --
// the job's own cgroup, or its process tree, as the ledger's decisions count
// it -- and keeps the most; the first time that passes what the job reserved,
// it says so in a fixed reservation's entry (`over`). A live job publishes
// its observed peak instead, without claiming to have exceeded a forecast.
// It runs beside the job's own work, so a job that blocks in a child
// process for minutes is sampled all the same. It writes no verdict, sends no
// signal, and ends with the reservation.
//
// Two ways in:
//
//   - On a thread of the job's own process (reserveJob): it keeps the peak
//     in the shared cell it is handed, and the job adds it to the history
//     when it releases the reservation.
//   - As a process of its own, for a job that `admit.ts` has become:
//
//       node tooling/gate/memory-watch.ts <ledger> <reservation> <history> <key> <job|worker|case> <workers> <scope> [<case key>]
//
//     A case-sized key's watcher (`case`, one worker) is handed its case
//     history and the case's key there, and adds the peak to that case.
//
//     It does not count itself, and once the reservation has ended (released,
//     dropped, or its owner gone) it adds the most it saw, per worker, to the
//     scheduling history under the job's key (step-scheduling.ts) and exits.
//
// On the machine's ledger, in the admission trial, it also follows the job for
// the trial log (live-admission.ts's TrialFollow): both ways in take its
// `settled` sample a minute after the start, which a process that becomes
// its command never could; the process writes its `end` record, and on a
// thread the job's own release does.
import { setTimeout as pause } from "node:timers/promises";
import { isMainThread, parentPort, workerData } from "node:worker_threads";
import { admittedEntry, entryGroup, entryUsage, noteOver, noteSampledPeak, recordJobPeak, trialFollow, WATCH_MS } from "./memory-ledger.ts";
import type { TrialFollow } from "./live-admission.ts";
import {HostObservationError,hostObservations} from "./host-observations.ts";
import {recordWorkerTerminal} from './worker-lifecycle.ts';
import { KEY } from "./step-scheduling.ts";
import {enterWatcherFlush} from "./memory-watch-scope.ts";
import {ToolingInstrumentError} from "./step-result.ts";
import {registerCommandCloser,runAsCommand} from '../differential/command-entry/main.ts';

/**
 * Samples reservation `id` in `ledger` until it ends, and returns the most it
 * held; `seen` is told each new most. `exclude` is a process in the measure
 * that is not the job's.
 */
export async function watchReservation(ledger: string, id: string, key: string, options: { exclude?: number; seen?: (bytes: number) => void; signal?: AbortSignal; env?:NodeJS.ProcessEnv;
  /** The trial's follow: its `settled` sample is taken here; `observeCgroup` also reads the job's cgroup for the `end` this caller writes. */
  follow?: TrialFollow; observeCgroup?: boolean } = {}): Promise<number> {
  let peak = 0, over = false;
  for (;;) {
    const entry = admittedEntry(ledger, id);
    if (entry === null) return peak;
    options.follow?.tick();
    if (options.observeCgroup) options.follow?.observe(entryGroup(entry));
    try {
      const held = entryUsage(entry, { exclude: options.exclude,env:options.env });
      if (held > peak) {
        peak = held; options.seen?.(peak);
        if (entry.liveUse) await noteSampledPeak(ledger, id, peak);
      }
    } catch(error) { if(error instanceof HostObservationError)throw error; /* one sample missed: a process or cgroup went as it was read */ }
    if (!entry.liveUse && !over && peak > entry.bytes) {
      over = true;
      try { await noteOver(ledger, id, key); } catch { /* the entry says less; the history still learns the peak */ }
    }
    try { await pause(WATCH_MS, undefined, { signal: options.signal }); }
    catch (error) { if (options.signal?.aborted) return peak; throw error; }
  }
}

// Register the service before accepting work. A stop queued during module
// loading is handled normally, after the synchronous module graph evaluates.
function startThread():void {
  const port=parentPort;
  if(!port)throw new Error('memory sampler has no parent port');
  const {ledger,id,key,peak,terminal,observations}=workerData as {ledger:string;id:string;key:string;peak:SharedArrayBuffer;terminal:SharedArrayBuffer;observations:NodeJS.ProcessEnv};
  recordWorkerTerminal(new BigInt64Array(terminal),()=>hostObservations(observations).wallNow());
  const cell=new BigInt64Array(peak),ending=new AbortController();
  let started=false;
  port.on('message',(message:{kind:string})=>{
    if(message.kind==='stop')ending.abort();
    else if(message.kind==='start'){
      if(started)throw new Error('memory sampler started twice');started=true;
      const follow=trialFollow(ledger,id,observations);
      void watchReservation(ledger,id,key,{env:observations,signal:ending.signal,seen:bytes=>Atomics.store(cell,0,BigInt(bytes)),...(follow?{follow}:{})}).then(most=>{
        port.postMessage({kind:'stopped',peak:most});port.close();
      },error=>{port.close();throw error;});
    }else throw new Error('memory sampler received an unknown message');
  });
}
async function main():Promise<void> {
  const [ledger,id,history,key,basis,workers,scope,caseKey,...extra]=process.argv.slice(2),units=Number(workers);
  if(!ledger||!id||!history||!scope||!key||!KEY.test(key)||(basis!=="job"&&basis!=="worker"&&basis!=="case")||!Number.isSafeInteger(units)||units<1
    ||(basis!=="worker"&&units!==1)||(basis==="case")!==(caseKey!==undefined)||extra.length)
    throw new Error('usage: node tooling/gate/memory-watch.ts <ledger> <reservation> <history> <key> <job|worker|case> <workers> <scope> [<case key>]');
  const ending=new AbortController(),follow=trialFollow(ledger,id,process.env);
  const watch=watchReservation(ledger,id,key,{exclude:process.pid,signal:ending.signal,...(follow?{follow,observeCgroup:true}:{})});
  const unregister=registerCommandCloser('memory watcher '+key,{cancel:()=>ending.abort(),close:()=>ending.abort(),closed:async()=>{await watch;}});
  try{
  const most=await watch;
  follow?.end(most);
  if(most>0)try{
    enterWatcherFlush(scope,process.env);
    const warning=recordJobPeak({history,units,sampleBasis:basis,...(caseKey===undefined?{}:{case:{history,key:caseKey}})},key,most);
    if(warning)throw Error(warning);
  }catch(error){throw new ToolingInstrumentError('tooling-setup',`memory: ${key}'s peak is not in its history: ${String(error)}`,{cause:error});}
  }finally{unregister();}
}
if(!isMainThread)startThread();
else runAsCommand(import.meta.url,async()=>{try{await main();return undefined;}catch(error){console.error(String(error));return 2;}});
