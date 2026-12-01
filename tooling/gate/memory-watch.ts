// The sampler of a started job's memory peak (job-admission.ts's `admitJob`,
// admit.ts). On a thread of the job's own process, every WATCH_MS it reads
// what the job's measure holds (live-admission.ts's `jobCharge`: its cgroup,
// or its owner's process tree) and keeps the most in the shared cell it is
// handed; the job adds that peak to its key's history when it ends. A thread
// samples a job that blocks in a child process for minutes all the same. It
// writes no verdict and sends no signal.
import { setTimeout as pause } from "node:timers/promises";
import { isMainThread, parentPort, workerData } from "node:worker_threads";
import { jobCharge, type JobMeasure } from "./live-admission.ts";
import { CgroupDeparted, HostObservationError, hostObservations, type HostObservations } from "./host-observations.ts";
import { recordWorkerTerminal } from "./worker-lifecycle.ts";

/** How often a job's peak is sampled. */
export const WATCH_MS = 1000;

/**
 * Samples `measure` until `signal` aborts, and returns the most it held; `seen`
 * is told each new most. A missed sample (a process or cgroup that went as it
 * was read) is skipped; a missing observation capability fails by name.
 */
export async function watchPeak(measure: JobMeasure, host: Pick<HostObservations, "cgroupCharge" | "processCharge">,
  options: { seen?: (bytes: number) => void; signal?: AbortSignal; everyMs?: number } = {}): Promise<number> {
  let peak = 0;
  for (;;) {
    try {
      const held = jobCharge(measure, host);
      if (held > peak) { peak = held; options.seen?.(peak); }
    } catch (error) { if (error instanceof HostObservationError && !(error instanceof CgroupDeparted)) throw error; }
    try { await pause(options.everyMs ?? WATCH_MS, undefined, { signal: options.signal }); }
    catch (error) { if (options.signal?.aborted) return peak; throw error; }
  }
}

// Register the service before accepting work. A stop queued during module
// loading is handled normally, after the synchronous module graph evaluates.
function startThread(): void {
  const port = parentPort;
  if (!port) throw new Error("memory sampler has no parent port");
  const { measure, peak, terminal, observations } = workerData as { measure: JobMeasure; peak: SharedArrayBuffer; terminal: SharedArrayBuffer; observations: NodeJS.ProcessEnv };
  const host = hostObservations(observations);
  recordWorkerTerminal(new BigInt64Array(terminal), () => host.wallNow());
  const cell = new BigInt64Array(peak), ending = new AbortController();
  let started = false;
  port.on("message", (message: { kind: string }) => {
    if (message.kind === "stop") ending.abort();
    else if (message.kind === "start") {
      if (started) throw new Error("memory sampler started twice");
      started = true;
      void watchPeak(measure, host, { signal: ending.signal, seen: bytes => Atomics.store(cell, 0, BigInt(bytes)) }).then(most => {
        port.postMessage({ kind: "stopped", peak: most }); port.close();
      }, error => { port.close(); throw error; });
    } else throw new Error("memory sampler received an unknown message");
  });
}
if (!isMainThread) startThread();
