import {childTemporary, FIXED_AMBIENT} from './host-environment.ts';
import { commandWorker } from "../census/worker-memory.ts";
// The CPU time a child process spends itself, sampled from /proc while it
// runs: `utime + stime` of the process (every thread of it), not of the
// children it starts. The native frontend runs in this process, so its CPU
// time is included; external compiler/linker processes are not.
//
// Sampled rather than taken from a wrapper such as /usr/bin/time, which would
// stand between the caller and the process: a signal would arrive as an exit
// status and a timeout's SIGTERM would kill the wrapper and leave the compiler
// running. The last sample is at most one interval before the process ends,
// so a measurement is short by at most that much per busy thread.
import { readFileSync, mkdirSync, rmSync } from "node:fs";
import { randomUUID } from "node:crypto";
import { execFileSync, spawn, spawnSync } from "node:child_process";
import { homedir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { prepareChildObserver, readChildUsage } from "./child-rusage.ts";
import { COUNTER_SCOPE, counterProblem } from "./compile-counter.ts";
import { COMMAND_STARTUP_BOUND_MS, stepStartupDelay } from "./command-liveness.ts";
import { hostObservations } from "./host-observations.ts";
import { readProcessStat, unreadableIsAbsent } from "../differential/process-stat/main.ts";

let TICK = 100;
try { TICK = Number(execFileSync("getconf", ["CLK_TCK"], { encoding: "utf8" }).trim()) || 100; } catch {}
export const SAMPLE_MS = 200;

/**
 * Seconds of CPU `pid` has used so far, or null when /proc cannot say.
 * @param {number} pid
 * @param {import("../differential/process-stat/main.ts").StatReader} [readStat]
 */
export function cpuOf(pid, readStat) {
  // A sample is optional: a gone, unreadable or malformed record says nothing.
  const stat = readProcessStat(pid, readStat, unreadableIsAbsent);
  return stat === undefined ? null : stat.own / TICK;
}

/**
 * Follow `child` (a ChildProcess) until it exits; resolves to its CPU seconds,
 * or null if not one sample could be read (no /proc).
 */
export function followCpu(child) {
  let seen = null;
  const sample = () => {
    const c = cpuOf(child.pid);
    if (c !== null) seen = Math.max(seen ?? 0, c);
  };
  sample();
  const timer = setInterval(sample, SAMPLE_MS);
  return new Promise((resolve) => {
    child.on("exit", () => { clearInterval(timer); resolve(seen); });
    child.on("error", () => { clearInterval(timer); resolve(seen); });
  });
}

// Inheritance includes the launcher and every compiler thread, including
// threads created after launch, and forked descendants. The measured hir
// commands have no descendants (no adjacent nts.config.ts, GIR imports,
// toolchain or oracle). A different command must inventory its children.
// Raw hybrid-PMU counts are summed: scaled counts double-count migration.
export const PERF_ARGS = ["stat", "--no-scale", "--no-big-num", "-e", "instructions:u"];
export { COUNTER_SCOPE, counterProblem } from "./compile-counter.ts";

/** Read raw counts from current human output or retained historical CSV. */
export function parsePerf(text) {
  let total = 0;
  let seen = false;
  for (const line of text.split("\n")) {
    const csv = line.split(",");
    const human = /^\s*(\d+|<not counted>)\s+(?:cpu_(?:core|atom)\/instructions\/u|instructions:u)(?:\s|$)/.exec(line);
    const value = csv.length >= 3 && /instructions/.test(csv[2]) ? csv[0].trim() : human?.[1];
    if (value === "<not counted>") { seen = true; continue; }
    if (value === undefined || value === "" || !Number.isFinite(Number(value))) continue;
    seen = true;
    total += Number(value);
  }
  return seen ? total : null;
}

/**
 * @param {string} perf
 * @param {unknown} receipt
 * @param {string} id
 * @param {number | null} status
 */
export function joinCountedMeasurement(perf, receipt, id, status) {
  const row = { counter_scope: COUNTER_SCOPE, instructions: parsePerf(perf), status };
  try {
    const usage = readChildUsage(receipt);
    const identity = /** @type {{receipt?: string, waited_pid?: number}} */ (receipt);
    if (identity.receipt !== id || identity.waited_pid !== usage.pid)
      throw new Error("waited-command CPU receipt identity mismatch");
    // Perf prints the recorder's launch ID in its command header. Validate
    // the counter bytes as well as the receipt before joining either reading.
    const headers = [...perf.matchAll(/^[ \t]*Performance counter stats for (.+)$/gm)];
    const counterId = /^'[^\r\n]*?\/phase-child --counted ([a-f0-9-]{36}) /.exec(headers[0]?.[1] ?? "")?.[1];
    if (headers.length !== 1 || counterId !== id)
      throw new Error("perf counter launch identity mismatch");
    if (usage.exec_errno)
      throw new Error(`waited command failed to exec (errno ${usage.exec_errno})`);
    // A missed perf wait can also hide the workload's unsuccessful exit.
    if (usage.pid <= 0 || usage.exit !== status || usage.signal !== 0)
      throw new Error(`waited-command CPU receipt status mismatch (perf ${status}, command ${usage.exit}, signal ${usage.signal})`);
    return { ...row, user_s: usage.user_s, sys_s: usage.sys_s, cpu_s: usage.user_s + usage.sys_s, counter_error: null };
  } catch (error) {
    return { ...row, user_s: null, sys_s: null, cpu_s: null,
      counter_error: receipt === undefined ? "no waited-command CPU measurement" : String(error) };
  }
}

/** @param {string} path */
function readUsageReceipt(path) {
  try { return JSON.parse(readFileSync(path, "utf8")); }
  catch (error) {
    if (/** @type {NodeJS.ErrnoException} */ (error).code !== "ENOENT")
      throw new Error(`cannot read waited-command CPU receipt ${path}: ${String(error)}`);
    return undefined;
  }
}

/** Rejoin both retained observations before publishing a calibration.
 * @param {string} counterFile
 * @param {string} usageFile
 * @param {number | null} status
 */
export function readCountedMeasurement(counterFile, usageFile, status) {
  const prefix = resolve(counterFile) + ".wait4-";
  const path = resolve(usageFile);
  const id = /^([a-f0-9-]{36})\.json$/.exec(path.slice(prefix.length))?.[1];
  if (!path.startsWith(prefix) || !id) throw new Error(`CPU receipt does not belong to ${counterFile}`);
  return joinCountedMeasurement(readFileSync(counterFile, "utf8"), readUsageReceipt(path), id, status);
}

const EXTRA_EVENTS = ["cycles", "branches", "branch-misses", "cache-references", "cache-misses"];

/** Additional counters use explicit user-only events on one pinned CPU.
 * An inactive hybrid PMU is not a zero measurement of an active event. */
export function parseUserEvents(text, events) {
  const lines = text.split("\n").flatMap(line => {
    const c = line.split(",").map(x => x.trim());
    if (c.length >= 5) return [{value:c[0],event:c[2],runtime:c[3],percent:c[4],format:"csv"}];
    const m = /^\s*(\d+|<not counted>|<not supported>)\s+((?:cpu_(?:core|atom)\/[^\s]+\/u)|(?:[\w-]+:u))(?:\s+(.*))?$/.exec(line);
    if (!m) return [];
    const percent = /\((\d+(?:\.\d+)?)%\)\s*$/.exec(m[3] ?? "");
    const annotations = (m[3]?.match(/\([^)]*%/g) ?? []).length;
    if ((annotations && !percent) || annotations > 1) throw Error("malformed counter running percentage");
    // perf's human format omits the percentage when the event ran fully.
    return [{value:m[1],event:m[2],runtime:null,percent:percent?.[1] ?? "100",format:"human"}];
  });
  const result = {};
  for (const event of events) {
    const rows = lines.filter(c => c.event === `${event}:u` || c.event === `cpu_core/${event}/u` || c.event === `cpu_atom/${event}/u`);
    if (!rows.length || new Set(rows.map(c => c.event)).size !== rows.length) throw Error(`missing or duplicate event: ${event}`);
    const active = [], inactive = [];
    for (const c of rows) {
      if (c.value === "<not counted>" && /^cpu_(core|atom)\//.test(c.event)
        && /^0(?:\.0+)?$/.test(c.percent) && (c.format === "human" || /^0(?:\.0+)?$/.test(c.runtime))) {
        inactive.push(c.event); continue;
      }
      if (!/^\d+$/.test(c.value) || !Number.isSafeInteger(Number(c.value))
        || (c.format === "csv" && (!/^\d+(?:\.\d+)?$/.test(c.runtime) || Number(c.runtime) <= 0))
        || !/^\d+(?:\.\d+)?$/.test(c.percent) || Number(c.percent) < 99 || Number(c.percent) > 100)
        throw Error(`invalid, unsupported or multiplexed event: ${event}`);
      active.push({pmu:c.event,value:Number(c.value),running_percent:Number(c.percent),format:c.format});
    }
    if (active.length !== 1) throw Error(`event must run on one pinned PMU: ${event}`);
    if ((event === "instructions" || event === "cycles") && active[0].value <= 0) throw Error(`nonpositive event: ${event}`);
    result[event] = {...active[0], inactive};
  }
  return result;
}

/**
 * @param {string} command
 * @param {readonly string[]} args
 * @param {{timeoutMs?: number, events?: string[], cpu?: number}} [options]
 */
export function countedLaunch(command, args, {timeoutMs = 900_000, events = [], cpu} = {}) {
  if (!Array.isArray(events) || new Set(events).size !== events.length || events.some(e => !EXTRA_EVENTS.includes(e))) throw Error("invalid extra counter events");
  if (cpu !== undefined && (!Number.isSafeInteger(cpu) || cpu < 0 || cpu > 1023)) throw Error("invalid pinned CPU");
  if (events.length && cpu === undefined) throw Error("extra counters require an explicit pinned CPU");
  const perf = events.length ? ["stat", "--no-scale", "--no-big-num", "-e", ["instructions", ...events].map(e => e + ":u").join(",")] : PERF_ARGS;
  // Keep perf waiting through the TERM grace period so timeout can escalate
  // for a stubborn workload. The recorder restores TERM for the command.
  const argv = ["--signal=TERM", "--kill-after=5s", `${timeoutMs / 1000}s`,
    "env", "--ignore-signal=TERM", "perf", ...perf];
  return {command: cpu === undefined ? "timeout" : "taskset", args: cpu === undefined ? argv : ["-c", String(cpu), "timeout", ...argv],
    target: [command,...args], events: events.length ? ["instructions",...events] : []};
}

/** @type {import("./child-rusage.ts").ChildObserver | undefined} */
let countedObserver;
/** @param {NodeJS.ProcessEnv} env */
function observerFor(env) {
  if (countedObserver) return countedObserver;
  const own = childTemporary(env, join(homedir(), ".cache/nts-compile-counters"), "wait4-");
  const prepared = prepareChildObserver(own.dir, own.env);
  if (!prepared.observer) {
    rmSync(own.dir, { recursive: true, force: true });
    throw new Error(prepared.error);
  }
  process.once("exit", () => rmSync(own.dir, { recursive: true, force: true }));
  return countedObserver = prepared.observer;
}

/**
 * @param {import("./child-rusage.ts").ChildObserver} observer
 * @param {string} counterFile
 * @param {readonly string[]} target
 */
function countedTarget(observer, counterFile, target) {
  const id = randomUUID();
  const usageFile = `${resolve(counterFile)}.wait4-${id}.json`;
  return { id, usageFile, args: [observer.binary, "--counted", id, usageFile, "--", ...target] };
}

/** @type {string | null | undefined} */
let probed;
/** A bounded launch probe; attachment to an already-running process is forbidden. */
export function instructionsWork() {
  if (probed !== undefined) return probed;
  try {
    const env = { ...process.env, ...FIXED_AMBIENT };
    const observer = observerFor(env);
    const launch = countedLaunch("sh", ["-c", "i=0; while [ $i -lt 10000 ]; do i=$((i+1)); done"], { timeoutMs: 120_000 });
    const target = countedTarget(observer, join(observer.directory, "preflight"), launch.target);
    const r = spawnSync(launch.command, [...launch.args, "--", ...target.args], { encoding: "utf8", env });
    probed = r.error ? `cannot launch perf (${r.error.message})`
      : r.status !== 0 ? `count preflight ended by ${r.signal ?? r.status}: ${r.stderr?.trim() ?? ""}`
      : counterProblem(joinCountedMeasurement(r.stderr ?? "", readUsageReceipt(target.usageFile), target.id, r.status));
  } catch (error) { probed = String(error); }
  return probed;
}

/** Capture the startup clock before spawn. The launcher can reach bounded
 * entry while its parent is off CPU. The warning goes to the step's stderr.
 * @param {ReturnType<typeof commandWorker>} worker
 * @returns {((child: import("node:child_process").ChildProcess) => void) | undefined}
 */
function prepareCountedStartup(worker) {
  const describe = worker?.stepStartup;
  if (!worker || !describe) return;
  const failed = (/** @type {unknown} */ error) => {
    process.stderr.write(`cannot observe counted worker startup for ${worker.scope.unit}: ${String(error)}\n`);
  };
  try {
    const now = hostObservations(worker.scope.env).now;
    const delayed = stepStartupDelay(now(), COMMAND_STARTUP_BOUND_MS);
    return child => {
      const stop = () => clearInterval(timer);
      const timer = setInterval(() => {
        try {
          if (worker.ready()) { stop(); return; }
          const reason = delayed(now());
          if (reason) { stop(); process.stderr.write(`${reason}: ${describe()}\n`); }
        } catch (error) { stop(); failed(error); }
      }, SAMPLE_MS).unref();
      child.once("exit", stop);
      child.once("error", stop);
    };
  } catch (error) {
    failed(error);
    return undefined;
  }
}

/**
 * Launch under perf before exec can create a thread. GNU timeout owns its child
 * process group and forwards termination to the whole run; killing a wrapper
 * alone would leave the compiler running. Its deadline is only a hang guard:
 * every nonzero status (including timeout's 124/137) invalidates the count.
 * The raw file belongs to the caller's run and is never deleted here.
 */
export function spawnCounted(command, args, { counterFile, timeoutMs = 900_000, events = [], cpu, ...options }) {
  if (!counterFile) throw new Error("a retained counterFile is required");
  const output = resolve(counterFile);
  mkdirSync(dirname(output), { recursive: true });
  const launch = countedLaunch(command,args,{timeoutMs,events,cpu});
  const target = countedTarget(observerFor(options.env ?? process.env), output, launch.target);
  const argsWithCounter = [...launch.args, "-o", output, "--", ...target.args];
  // Resource ownership wraps perf. Counting starts at the recorder's exec,
  // after cgroup setup, and includes the command through inheritance.
  const worker = commandWorker(launch.command, argsWithCounter, options.env);
  const watchStartup = prepareCountedStartup(worker);
  let child;
  try {
    child = spawn(worker ? "systemd-run" : launch.command, worker?.scope.argv ?? argsWithCounter,
      { ...options, env: { ...(worker?.scope.env ?? options.env ?? process.env), ...FIXED_AMBIENT } });
  } catch (error) { worker?.close(); throw error; }
  watchStartup?.(child);
  const measurement = new Promise((resolve) => {
    /** @type {string | undefined} */
    let launchError;
    child.on("error", (error) => { launchError = error.message; });
    child.on("close", (status, signal) => {
      let raw = "";
      try { raw = readFileSync(output, "utf8"); } catch {}
      let usage, receiptError;
      try { usage = readUsageReceipt(target.usageFile); }
      catch (error) { receiptError = String(error); }
      const row = { ...joinCountedMeasurement(raw, usage, target.id, status),
        counter_file: output, usage_file: target.usageFile, signal };
      let metricError;
      if (launch.events.length) {
        try { row.metrics = parseUserEvents(raw,launch.events); row.counter_cpu = cpu; }
        catch (error) { metricError = error.message; }
      }
      let boundaryError;
      try {
        try {
          const memory = worker?.observation({status,signal,...(launchError?{error:new Error(launchError)}:{})});
          if (memory) row.memory = memory;
        } finally { worker?.close(); }
      } catch (error) { boundaryError = `counter worker boundary: ${String(error)}`; }
      row.counter_error = launchError ?? boundaryError ?? metricError ?? (signal ? `counter run ended by ${signal}`
        : status !== 0 ? `counter run exited ${status}` : receiptError ?? counterProblem(row));
      resolve(row);
    });
  });
  return { child, measurement };
}
