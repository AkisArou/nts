// One in-flight case per kernel-bounded worker, preserving survivor verdicts.
// The worker slice retains OOM evidence until its generation retires.
//
// Each in-flight case holds one gate token (`token`, via the feed) from its
// dispatch until it is answered, requeued or lost, or its worker fails; a
// worker that stops while it waits for one withdraws the wait, and a grant
// that won that race comes back as a returned offer (the summary's
// `returnedOffers`). The workers themselves never ask: what they run is
// already counted.
//
// The pool's memory is its job's (job-admission.ts's `admitJob`): inside a
// gate step, the run's; alone, its own start in the machine's line, whose
// peak goes to its key's history. The resident run's aggregate budget is the
// kernel's cap on it. No case asks for memory of its own.
import { PressureError, ToolingInstrumentError } from "../gate/step-result.ts";
import { spawn } from "node:child_process";
import { createInterface } from "node:readline";
import { createFeed, type CaseToken,type FeedOffer } from "../gate/admission.ts";
import { admitJob, type JobAdmission } from "../gate/job-admission.ts";
import { hostObservations, parseCgroupCharge as cgroupCharge } from "../gate/host-observations.ts";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { MemoryRun, memoryCause, memoryDisposition, caseBudgetMessage, type MemoryCounters, type MemoryCause } from "./worker-memory.ts";
import {registerCommandCloser} from '../differential/command-entry/main.ts';
import {registerCaseScope,releaseToken,type TokenRelease} from '../gate/case-context.ts';

import {workerRoleValues} from './worker-identity.ts';

export type ResidentPoolOptions = {
  paths: string[];
  jobs: number;
  memory: MemoryRun;
  workerBytes: number;
  command?: string;
  args: (index: number) => string[];
  onRow: (row: any) => void;
  report?: (message: string) => void;
  token: CaseToken;
  /** What the job is, when the pool admits one of its own. */
  what?: string;
  /** Its key in the scheduling history, when the pool admits one of its own: where its peak goes. */
  key?: string;
  /** Reclaim a warm producer's heaps after this many completed cases. */
  recycleAfterCases?: number;
  /**
   * Reclaim them at once after a case that leaves its worker holding more
   * than this, on the history's basis (cgroupCharge): a heavy case's
   * heaps are then neither held through the cases after it nor measured as
   * theirs. `charge` reads a worker slice's charge (its group).
   */
  recycleAboveBytes?: number;
  charge?: (group: string) => number;
};

/** Supplied counter decisions: a descendant's cap is not this worker's cap.
 * Only a completed producer report can account for a descendant-only event. */
export function workerMemoryCause(before:MemoryCounters,after:MemoryCounters,localBefore:number,localAfter:number,
  aggregateBefore:number,aggregateAfter:number,completed:boolean):MemoryCause|undefined {
  if(after.oom<before.oom||localAfter<localBefore)throw Error('resident cap: memory counters went backwards');
  const cause=memoryCause({...before,oom:localBefore},{...after,oom:localAfter},aggregateBefore,aggregateAfter);
  if(completed&&cause==='system-pressure'&&after.oom>before.oom)return undefined;
  return cause;
}

const sliceCharge = (group: string) => cgroupCharge(readFileSync(join("/sys/fs/cgroup", group, "memory.current"), "utf8"), readFileSync(join("/sys/fs/cgroup", group, "memory.stat"), "utf8"));

type Dispatch = { path: string; ordinal: number };
type Pressure = { dispatch?: Dispatch; cause: "aggregate-pressure" | "system-pressure"; kills: number };

async function round({ jobs, memory, workerBytes, command = process.execPath, args, onRow, report = () => {}, token, recycleAfterCases, recycleAboveBytes, charge = sliceCharge }: ResidentPoolOptions,
  work: Dispatch[], isolated: boolean, accounting:{returnedOffers:number}, indexOffset = 0) {
  const exclusive = isolated || Math.min(jobs, work.length) === 1;
  const signal = memory.closingSignal;
  const queue = createFeed(work.map((_, index) => String(index)), {
    token: (entry, signal) => token(work[Number(entry)]!.path, signal),
  });
  const pressure: Pressure[] = [];
  const incidents:unknown[]=[];
  const tasks: Promise<void>[] = [];
  let idleRestarts = 0, cancelled = false;
  const countIdleRestart = () => {
    if (++idleRestarts > work.length + jobs) throw new PressureError(`resident pressure prevented worker startup or idle admission after ${idleRestarts} restarts`);
  };
  const unregister=registerCommandCloser('resident case feed',{close:()=>{cancelled=true;memory.close();},closed:async()=>{await Promise.allSettled(tasks);await memory.closed;}});
  const worker = async (index: number) => {
    let again = true;
    let returned=Promise.resolve();
    while (again && !memory.closing) {
      await returned;
      const offered=await queue.reserve({signal,exited:()=>signal.aborted,end:()=>{}});
      if(!offered)break;
      let bound:ReturnType<MemoryRun['worker']>|undefined;
      let childClosed:Promise<void>=Promise.resolve(),draining:Promise<void>|undefined,feedFlight:Promise<unknown>=Promise.resolve();
      const drain=()=>draining??=Promise.resolve().then(async()=>{
        const failures:unknown[]=[];
        try{await childClosed;}catch(error){failures.push(error);}
        try{await returned;}catch(error){failures.push(error);}
        if(bound){try{bound.close();await bound.closed;}catch(error){failures.push(error);}}
        if(!offered.committed){try{await offered.return();}catch(error){failures.push(error);}}
        if(failures.length)throw new AggregateError(failures,'resident worker generation failed to drain');
      });
      try{
      if(memory.closing){await drain();break;}
      bound=memory.worker(index,workerBytes);
      const current=bound;
      const counters=()=>current.observe(()=>current.counters());
      const initial = counters();
      if (initial === "slice-removed") {
        report(`resident worker ${index}: ${initial}`);
        countIdleRestart();
        await drain();
        continue;
      }
      again = await new Promise<boolean>((resolve, reject) => {
        let before = initial;
        let aggregateBefore = memory.aggregateOoms();
        const scope = current.scope(command, args(index + indexOffset));
        assignOwnedValues(scope.env,{...workerRoleValues({pool:'1',
          concurrency:exclusive?'exclusive':'parallel'}),NTS_GATE_TOKEN_HELD:'1'});
        const child = spawn("systemd-run", scope.argv, { stdio: ["pipe", "pipe", "inherit"], env: scope.env });
        const stopped = new AbortController();
        let exited = false;
        let restarting = false;
        let resolveClosed!:()=>void;childClosed=new Promise<void>(resolve=>{resolveClosed=resolve;});
        let completedCases = 0;
        let active: Dispatch | undefined;
        let release: (() => void) | undefined=offered.release;
        const returnToken = () => {
          const held = release;
          release = undefined;
          if(held){returned=releaseToken(held);void returned.catch(fail);}
        };
        const finish = (row?: any,lostReason?:string) => {
          if (!active) throw new Error(`worker ${index} answered without an in-flight case`);
          returnToken();
          const dispatch = active;
          active = undefined;
          const delivered=row!==undefined;
          if(delivered)onRow({...row,residentPressureRetries:Number(isolated)});
          const after = counters();
          if (after === "slice-removed") {
            if (!delivered && !memory.closing) incidents.push(new Error(`worker ${index} lost ${dispatch.path}; ${after}`));
            return true;
          }
          const aggregateAfter = memory.aggregateOoms();
          const cause=workerMemoryCause(before,after,before.localOom,after.localOom,aggregateBefore,aggregateAfter,delivered);
          if(delivered){
            before = after;
            aggregateBefore = aggregateAfter;
            if(cause==='own-limit'){incidents.push(new ToolingInstrumentError('tooling-setup',`resident worker for ${dispatch.path} exceeded its own ${current.bytes} byte cap beside its completed report`));return true;}
            if(cause)throw new PressureError(`resident case ${dispatch.path} completed beside ${cause}; its enclosing memory observation holds the run`);
            return row.bucket==='timeout';
          }
          if (memoryDisposition(cause, exclusive ? "exclusive" : "parallel") === "budget") {
            onRow({ path: dispatch.path, bucket: "memory-cap", why: cause === "own-limit" ? "worker's own resident limit fired" : caseBudgetMessage(dispatch.path, memory.budgetBytes),
              residentWorkerBytes: current.bytes, residentRunBytes: memory.budgetBytes, residentPressureRetries: Number(isolated) });
            return true;
          }
          if (cause) {
            if (isolated) throw new PressureError(`resident instrument failure: isolated replay of ${dispatch.path} was killed by ${cause}, without an own-limit OOM`);
            pressure.push({ dispatch, cause: cause as Pressure["cause"], kills: after.kills - before.kills });
            report(`resident pressure: requeued ${dispatch.path} after ${cause}; no verdict recorded`);
            return true;
          }
          // This finite case is missing, but its neighbours may still return
          // completed assertions. Drain them before raising the instrument.
          incidents.push(new Error(`worker ${index} lost ${dispatch.path}; ${lostReason??'no completed report'}; no OOM kill recorded`));
          return true;
        };
        const fail = (error: unknown) => {
          exited = restarting = true;
          stopped.abort();
          returnToken();
          try { current.stop(scope); } catch {}
          reject(error);
        };
        const ending = () => exited || restarting || current.counterTerminal !== undefined;
        const dispatch=async(offer:FeedOffer)=>{
            const entry=offer.path,granted=offer.release;
            if (active !== undefined) {
              await releaseToken(granted);
              throw new Error(`worker ${index} already owns ${active.path}`);
            }
            // Owned before anything here can throw, so a failure returns it.
            release = granted;
            if (!ending()) {
              const group=readFileSync(scope.ready,'utf8').trim().replace(/^0::/,'');
              await registerCaseScope((granted as TokenRelease).case,current.group,current.bytes,group);
            }
            if(ending()){returnToken();await offer.return();return;}
            // Return the offer and retain the idle baseline for close to classify.
            // An own OOM without a kill leaves the scope alive, so stop it too.
            const idle = counters();
            if(idle==="slice-removed"||idle.oom!==before.oom||idle.kills!==before.kills){current.stop(scope);returnToken();await offer.return();return;}
            before = idle;
            aggregateBefore = memory.aggregateOoms();
            active = work[Number(entry)]!;
            child.stdin.write(`${active.path}\n`);
            offer.commit();
          };
        const feed = () => {
          feedFlight=returned.then(async()=>{
            const offer=await queue.reserve({
              end:()=>child.stdin.end(),exited:ending,
              signal:AbortSignal.any([stopped.signal,signal]),
            });
            if(!offer)return;
            try{await dispatch(offer);}
            catch(error){
              if(!offer.committed){try{await offer.return();}catch(cleanup){throw new AggregateError([error,cleanup],'resident dispatch and offer return failed',{cause:error});}}
              throw error;
            }
          }).catch(fail);
          return feedFlight;
        };
        child.on("error", fail);
        child.stdin.on("error", (error) => { if (!exited && !restarting) fail(error); });
        createInterface({ input: child.stdout }).on("line", (line) => {
          try {
            const row = JSON.parse(line);
            if (row.path !== active?.path) throw new Error(`worker ${index} answered ${row.path}, expected ${active?.path}`);
            const answered = row.path;
            const failed = finish(row);
            const recycled = recycleAfterCases !== undefined && ++completedCases >= recycleAfterCases;
            const held = recycleAboveBytes === undefined || failed || recycled ? 0 : current.observe(()=>charge(current.group));
            if (failed || recycled || held === "slice-removed" || held > recycleAboveBytes!) {
              restarting = true;
              if(recycled&&!failed)report(`resident worker ${index}: recycling after ${completedCases} completed cases`);
              if(typeof held==="number"&&held>recycleAboveBytes!)report(`resident worker ${index}: recycling after ${answered} left it holding ${Math.round(held/2**20)} MiB`);
              current.stop(scope);
            } else {
              void feed();
            }
          } catch (error) { fail(error); }
        });
        child.on("exit", () => { exited = true; });
        // 'close' follows all stdout lines, unlike 'exit'. A final valid answer
        // must be consumed before deciding whether the process lost a case.
        child.on("close", (code, signal) => {
          exited = true;
          stopped.abort();
          try {
            const entered = current.ready(scope);
            if (active !== undefined && !restarting) {
              restarting = finish(undefined,`controller exited ${signal??code}`);
            } else if (!restarting) {
              const after = counters();
              if (after !== "slice-removed") {
                const cause = memoryCause(before, after, aggregateBefore, memory.aggregateOoms());
                if (cause === "own-limit") throw new Error(`resident instrument failure: idle worker ${index} reached its own limit without an in-flight case`);
                if (cause) {
                  if (isolated) throw new PressureError(`resident instrument failure: idle worker ${index} was killed by ${cause} in isolated replay`);
                  countIdleRestart();
                  pressure.push({ cause, kills: after.kills - before.kills });
                  report(`resident pressure: idle worker ${index} killed by ${cause}; restarting without a case replay`);
                  restarting = true;
                } else if (code !== 0 || !entered) {
                  throw new Error(`worker ${index} exited ${signal ?? code} without an in-flight case; no OOM kill recorded`);
                }
              }
            }
            current.stop(scope);
            const terminal = current.counterTerminal;
            if (terminal) {
              report(`resident worker ${index}: ${terminal}`);
              if (!offered.committed && !memory.closing) countIdleRestart();
            }
            resolve(Boolean(restarting || terminal) && !memory.closing && queue.dispatched < work.length);
          } catch (error) { reject(error); }
          // Its process is gone, so no case of this worker runs any more,
          // whichever way the classification above ended.
          finally { returnToken();resolveClosed(); }
        });
        const start = async () => {
          const host = hostObservations();
          const deadline = host.now() + 15_000;
          while (!current.ready(scope)) {
            if (ending()) return; // close classifies startup pressure or setup failure.
            if (host.now() >= deadline) throw new Error(`resident cap: worker ${index} scope did not become ready`);
            await new Promise((resume) => setTimeout(resume, 10));
          }
          await dispatch(offered);
        };
        void start().catch(fail);
      });
      await drain();await feedFlight;
      }catch(error){
        try{await drain();}catch(cleanup){throw new AggregateError([error,cleanup],'resident worker failed and did not drain',{cause:error});}
        throw error;
      }
    }
    await returned;
  };
  try {
    for (let index = 0; index < Math.min(jobs, work.length); index++) tasks.push(worker(index));
    await Promise.all(tasks);
    if(incidents.length===1)throw incidents[0];
    if(incidents.length)throw new AggregateError(incidents,incidents.map(String).join('; '));
    accounting.returnedOffers+=queue.returnedOffers;
    cancelled ||= memory.closing;
  } catch (error) {
    memory.close();
    await memory.closed;
    await Promise.allSettled(tasks);
    throw error;
  } finally {
    memory.close();
    await memory.closed;unregister();
  }
  return { pressure, cancelled };
}


export type ResidentPoolSummary = {
  pressureRequeues: number; idlePressureRestarts: number; aggregatePressureKills: number; systemPressureKills: number; isolatedReplays: number;
  returnedOffers:number;
};

/** Each input has one final row. Parallel pressure is retried once, alone in
 * fresh cgroups after every parallel scope and its charges have been removed. */
export async function runMemoryWorkers(options: ResidentPoolOptions): Promise<ResidentPoolSummary> {
  if(options.recycleAfterCases!==undefined&&(!Number.isSafeInteger(options.recycleAfterCases)||options.recycleAfterCases<1)){
    options.memory.close();
    await options.memory.closed;
    throw new ToolingInstrumentError('tooling-setup','resident worker recycling requires a positive completed-case count');
  }
  if(options.recycleAboveBytes!==undefined&&(!Number.isSafeInteger(options.recycleAboveBytes)||options.recycleAboveBytes<1)){
    options.memory.close();
    await options.memory.closed;
    throw new ToolingInstrumentError('tooling-setup','resident worker recycling requires a positive byte bound');
  }
  if (typeof options.token !== "function") {
    options.memory.close();
    await options.memory.closed;
    throw new ToolingInstrumentError("tooling-setup", "resident workers require an explicit token policy");
  }
  const { paths, memory, report = () => {} } = options;
  let budgetBytes: number;
  try { budgetBytes = memory.effectiveBudgetBytes(); }
  catch (error) { memory.close();await memory.closed; throw error; }
  let job: JobAdmission;
  try { job = await admitJob({ key: options.key ?? "resident-workers", what: options.what ?? `resident workers for ${paths.length} case(s)` }, { report }); }
  catch (error) { memory.close();await memory.closed; throw error; }
  try { return await rounds(options, budgetBytes); }
  // A job this pool started ends with it; one it ran inside is its job's.
  finally { job.release(); await job.closed; }
}

async function rounds(options: ResidentPoolOptions, budgetBytes: number): Promise<ResidentPoolSummary> {
  const { paths, jobs, report = () => {} } = options;
  const accounting={returnedOffers:0};
  let { pressure, cancelled } = await round(options, paths.map((path, ordinal) => ({ path, ordinal })), false, accounting);
  const replays = pressure.filter((p): p is Pressure & { dispatch: Dispatch } => p.dispatch !== undefined);
  const summary: ResidentPoolSummary = {
    pressureRequeues: replays.length,
    idlePressureRestarts: pressure.length - replays.length,
    aggregatePressureKills: pressure.filter(p => p.cause === "aggregate-pressure").reduce((n, p) => n + p.kills, 0),
    systemPressureKills: pressure.filter(p => p.cause === "system-pressure").reduce((n, p) => n + p.kills, 0),
    isolatedReplays: 0,
    returnedOffers:0,
  };
  for (const { dispatch } of replays.sort((a, b) => a.dispatch.ordinal - b.dispatch.ordinal)) {
    if (cancelled) break;
    ({ cancelled } = await round({ ...options, memory: new MemoryRun({ budgetBytes }), jobs: 1 }, [dispatch], true, accounting, jobs + summary.isolatedReplays));
    summary.isolatedReplays++;
  }
  summary.returnedOffers=accounting.returnedOffers;
  report(`resident pressure requeues: ${summary.pressureRequeues}; idle restarts ${summary.idlePressureRestarts}; aggregate kills ${summary.aggregatePressureKills}; system-wide kills ${summary.systemPressureKills}; isolated replays ${summary.isolatedReplays}; returned offers ${summary.returnedOffers}`);
  if (paths.length > 0 && summary.pressureRequeues / paths.length > 0.05) report("resident pressure advisory: over 5% of cases needed isolated replay; review the aggregate budget");
  return summary;
}
import {assignOwnedValues} from '../gate/environment-values.ts';
