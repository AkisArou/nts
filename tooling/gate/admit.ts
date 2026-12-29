// Run a command once the machine's line admits it, or say what the line holds:
//
//   node tooling/gate/admit.ts --key <name> [--memory-max <N|8G>] [--priority <rank>] [--what <label>] [--writes <folder>] -- <command> [args...]
//   node tooling/gate/admit.ts --status [--json]
//
// The command waits its turn in the machine's line (live-admission.ts), at
// its rank (`--priority`, else NTS_MEMORY_PRIORITY's, else an agent's),
// printing a line when it starts waiting and one when it starts. It is
// registered as a started job for as long as it runs, so the starts after it
// count what `--key`'s earlier runs say it is still expected to take; its
// peak, sampled while it runs, joins that key's history (step-scheduling.ts).
// Nothing is reserved or held for it.
//
// **Before it enters the line it waits for disk**, holding no place: until
// every disk it writes is at or above its floor (disk-capacity.ts). Those are
// the disks of its working folder, TMPDIR and CARGO_TARGET_DIR, and of each
// `--writes <folder>`. It reads free space and never reclaims: a reclamation
// can take minutes in which this process would answer no signal and keep no
// eviction watch, and the hourly upkeep and the waiting builds do it. A run
// again waits the same way; a job started inside another does not wait.
//
// **It runs in a slice of its own** among every rank's work, at its rank's
// CPU weight and OOM score, bound to the unit it was started in, so stopping
// that unit stops it (scopes/bound-slice.ts). `--memory-max` caps that slice,
// without swap. The command runs in a scope inside the slice, in a process
// group of its own; this process stays beside it, outside the slice, passes
// on a SIGINT, SIGTERM or SIGHUP it receives to the command's group, and
// exits with the command's status (128 plus the signal for a signal).
//
// **A command the machine's OOM killer took runs once more.** When the
// command ends, its slice's memory events say whether the kernel killed
// anything in it, and why (scopes/step-scope.ts's `killCause`): at the
// slice's own `--memory-max`, or a limit inside it, the command's own
// failure, never retried; at an enclosing cgroup's limit, not the machine's
// either; with no limit reached, the machine ran out of memory, which is
// infrastructure, not the command. That kill, when the command failed, is
// recorded (`oom-retry` in the line's log, which `--status` shows) and the
// command waits its turn again, in its first place, and runs once more. A
// second machine kill is recorded and ends with the command's status, named
// as infrastructure: it is never retried again. A command ended by a signal it
// was passed is never retried, and neither is one that succeeded: a kill
// inside it, such as a test's fixture or a gate step its runner already ran
// again, did not decide its result. A command that ended by a code rather
// than the kill's signal is said to have outlived a process killed inside it,
// never to have been killed.
//
// **An evicted command runs again.** At an agent's or the full check's rank,
// outside the measurement lock, the command's run is evictable: when memory
// runs short, the line's eviction watch (eviction.ts), which every admit.ts
// in the line takes its turn at, kills the newest such run's scope. That is
// recorded as `evicted`, never as a failure, and the command waits its turn
// again in its first place, by the same rule as every job. After EVICTIONS_MAX
// evictions it is not evicted again.
//
// Started inside another job (JOB_ENV, set for a gate step's tools and an
// admit.ts command's), it runs at once inside that one, attaches its growth
// there and becomes the command (execve), as its retry belongs to the job outside.
//
// With `--measurement-lock` (with-lock.sh), it also takes the measurement
// CPUs: their queue is waited in outside the line, so a CPU wait holds nobody
// behind it, and each attempt takes the CPUs with its start under the line's lock.
//
// Exit status: the command's; 125 when admit itself fails (usage, a slice
// that cannot start, a second concurrent job of a started job's own key
// inside it: live-admission.ts's `SameKeyNesting`), 126 when the command cannot be run, 127 when it is not
// found. A SIGINT, SIGTERM or SIGHUP while it waits withdraws it, and admit
// then ends by that signal.
//
// `--status` shows waiters, disk waits, started jobs, recent OOM retries, landing kernel
// protection and memory holders. `--json` gives the versioned memory envelope.
import { spawn } from "node:child_process";
import { accessSync, closeSync, constants, existsSync, openSync, readSync, statSync, writeSync } from "node:fs";
import { randomUUID } from "node:crypto";
import { basename, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { prepareCommandExec, registerCommandCloser, runAsCommand } from "../differential/command-entry/main.ts";
import { hostObservations, scopeMayHold, type HostObservations } from "./host-observations.ts";
import { admitLive, alive, appendLog, attachNested, countedJobGrowth, gib, growthDetail, JOB_ENV, jobCharge, largestPart, landingKernelProtection, leaveStarted, lineDir, lockLine,
  newJobId, parentClaim, ParentClaimError, SameKeyNesting, type StartedJob,
  parseBytes, readLine, readStarted, recentOomRetries, LINE_DIR, protectedGroups, writeStarted, type JointAdmission,
  enteredAt, readDiskPauses, type GrowthPart, type NestedDecision } from "./live-admission.ts";
import { LANDING_HOME } from "../landing/layout.ts";
import { impossiblePeaks, sharedHistories } from "./step-scheduling.ts";
import { lastReleaseWake, type ReleaseWake } from "../landing/release-wake.ts";
import { describeLayer, landingProtectionLayers, userManagerShow, type ManagerShow, type ProtectionLayer } from "./landing-protection.ts";
import { keyForecast, recordJobPeak, samplePeak, startedEntry } from "./job-admission.ts";
import { DiskCapacity } from "./disk-capacity.ts";
import { measurementAdmission, measurementWaiters, MeasurementBusy } from "./measurement-admission.ts";
import { EVICTIONS_MAX, evictableEntry, takeEviction, watchEvictions } from "./eviction.ts";
import { rankedScopeArgs, requireOwnUnit, startBoundSlice } from "./scopes/bound-slice.ts";
import { ancestorOoms, killCause, populated, waitForEmptyCgroup, type KillCause, type MemoryEvents } from "./scopes/step-scope.ts";
import { newToolingSlice, stopToolingSlice } from "./tooling-slice.ts";
import { ownedProcessGroup } from "./process-group.ts";
import { describeHolderRows, memoryHolders, type HeldJob, type MemoryHolders } from "./memory-holders.ts";
import { placeScopedOom, PRIORITIES, priorityOf, rankForOom, rankOfSlice, type Priority } from "./ranks.ts";
import { LEAN_FLAGS, leanProcess } from "./lean-process.ts";

const RANKS = PRIORITIES.join("|");
/** The status's rank column: as wide as the longest rank's name. */
const RANK_WIDTH = Math.max(...PRIORITIES.map(rank => rank.length));
const USAGE = `usage: node tooling/gate/admit.ts --key <name> [--memory-max <N|8G>] [--priority ${RANKS}] [--what <label>] [--writes <folder>] -- <command> [args...]\n`
  + "       node tooling/gate/admit.ts --status [--json]";
/** How many times the machine's OOM killer may end one command before it ends as infrastructure. */
export const MACHINE_KILL_RUNS = 2;
/** admit.ts's heap limit: its own heap holds about 8 MiB while it waits or supervises (lean-process.ts). */
export const ADMIT_HEAP_FLAGS = ["--max-old-space-size=64"] as const;
const SIGNAL_CODE: Readonly<Record<string, number>> = { SIGHUP: 1, SIGINT: 2, SIGKILL: 9, SIGTERM: 15 };
const ENTER_RANK = "--exec-in-rank";
const ENTRY = fileURLToPath(import.meta.url);

class Refusal extends Error {
  status: number;
  usage: boolean;
  constructor(message: string, status: number, usage = false) {
    super(message);
    this.status = status;
    this.usage = usage;
  }
}

// To fd 2 itself, never through process.stderr: on a pipe, that stream would
// set O_NONBLOCK on the descriptor, and the command inherits the descriptor.
function say(line: string): void {
  try { writeSync(2, `${line}\n`); } catch { /* there is nowhere left to say it */ }
}

type Options = { key: string; priority: Priority; what: string; command: string; args: string[]; writes: string[]; memoryMax?: number;
  measurement?: { lock: string; wait: boolean; quiet: boolean } };

function parse(argv: readonly string[]): Options {
  let what: string | undefined, key: string | undefined, memoryMax: number | undefined;
  let priority: Priority | undefined;
  let measurementLock: string | undefined, measurementWait = false, measurementQuiet = true;
  const writes: string[] = [];
  let at = 0;
  for (; at < argv.length && argv[at] !== "--"; at++) {
    const arg = argv[at]!, equals = arg.startsWith("--") ? arg.indexOf("=") : -1;
    const flag = equals > 0 ? arg.slice(0, equals) : arg;
    const value = (): string => {
      const given = equals > 0 ? arg.slice(equals + 1) : argv[++at];
      if (given === undefined) throw new Refusal(`${flag} needs a value`, 125, true);
      return given;
    };
    if (flag === "--memory-max") {
      try { memoryMax = parseBytes(value()); } catch (error) { throw new Refusal((error as Error).message, 125, true); }
    } else if (flag === "--measurement-lock") measurementLock = resolve(value());
    else if (flag === "--measurement-wait") measurementWait = true;
    else if (flag === "--measurement-no-quiet") measurementQuiet = false;
    else if (flag === "--key") key = value();
    else if (flag === "--priority") {
      const given = value();
      if (!(PRIORITIES as readonly string[]).includes(given)) throw new Refusal(`--priority is one of ${PRIORITIES.join(", ")}, not ${given}`, 125, true);
      priority = given as Priority;
    } else if (flag === "--what") what = value();
    else if (flag === "--writes") writes.push(resolve(value()));
    else throw new Refusal(`unknown argument ${arg}; the command goes after --`, 125, true);
  }
  const [command, ...args] = argv.slice(at + 1);
  if (key === undefined) throw new Refusal("--key names the job in the scheduling history", 125, true);
  if (command === undefined || command === "") throw new Refusal("no command after --", 125, true);
  try { priority ??= priorityOf(process.env); } catch (error) { throw new Refusal((error as Error).message, 125); }
  return { key, priority, what: what ?? [command, ...args].join(" "), command, args, writes, ...(memoryMax === undefined ? {} : { memoryMax }),
    ...(measurementLock === undefined ? {} : { measurement: { lock: measurementLock, wait: measurementWait, quiet: measurementQuiet } }) };
}

const runnable = (file: string) => {
  try { if (!statSync(file).isFile()) return false; accessSync(file, constants.X_OK); return true; }
  catch { return false; }
};

/** The file execvp would run for `command`, found before anything waits for it. */
function locate(command: string): string {
  if (command.includes("/")) {
    const file = resolve(command);
    if (runnable(file)) return file;
    throw existsSync(file) ? new Refusal(`${command}: not an executable file`, 126) : new Refusal(`${command}: no such file`, 127);
  }
  let seen = false;
  for (const dir of (process.env.PATH ?? "/usr/local/bin:/usr/bin:/bin").split(":")) {
    const file = resolve(dir || ".", command);
    if (runnable(file)) return file;
    seen ||= existsSync(file);
  }
  throw seen ? new Refusal(`${command}: not executable`, 126) : new Refusal(`${command}: command not found`, 127);
}

/** The program and arguments that run `file`: a script without an interpreter line runs under the shell, as execvp does. */
function invocation(file: string, args: readonly string[]): string[] {
  const head = Buffer.alloc(4);
  let fd: number | undefined;
  try { fd = openSync(file, "r"); readSync(fd, head, 0, 4, 0); } catch { /* the exec says why */ } finally { if (fd !== undefined) closeSync(fd); }
  const known = head.subarray(0, 2).toString("latin1") === "#!" || head.equals(Buffer.from([0x7f, 0x45, 0x4c, 0x46]));
  return known ? [file, ...args] : ["/bin/sh", file, ...args];
}

/** A cross-rank scope places its own score after systemd moves the process.
 * The ordinary same-rank route executes the command directly. */
function scopedInvocation(program: readonly string[], slice: string | undefined, caller: Priority): readonly string[] {
  const destination = slice === undefined ? undefined : rankOfSlice(slice);
  if (destination === undefined || destination === caller) return program;
  return [process.execPath, ENTRY, ENTER_RANK, caller, destination, ...program];
}

function execInRank(argv: readonly string[]): never {
  const [caller, destination, file, ...args] = argv;
  if (!file || !PRIORITIES.includes(caller as Priority) || !PRIORITIES.includes(destination as Priority))
    throw new Refusal("invalid scope OOM placement handoff", 125);
  const execve = process.execve?.bind(process);
  if (execve === undefined) throw new Refusal(`node ${process.version} cannot become another program (process.execve)`, 125);
  placeScopedOom(caller as Priority, destination as Priority);
  prepareCommandExec();
  try { return execve(file, [file, ...args], process.env); }
  catch (error) { throw new Refusal(`cannot run ${file}: ${(error as Error).message}`, 126); }
}

// ---------------------------------------------------------------------------
// The machine's kills.
// ---------------------------------------------------------------------------

/** A cgroup's memory events through `host`: over its subtree, and its own limit's `oom` from memory.events.local. */
export function cgroupEvents(host: Pick<HostObservations, "cgroupText">, group: string): MemoryEvents {
  const count = (file: string) => {
    const text = host.cgroupText(group, file);
    return (name: string) => Number(new RegExp(`^${name} (\\d+)$`, "m").exec(text)?.[1] ?? NaN);
  };
  const all = count("memory.events"), local = count("memory.events.local");
  const events = { max: all("max"), oom: all("oom"), oom_kill: all("oom_kill"), own_oom: local("oom") };
  if (!Object.values(events).every(Number.isSafeInteger)) throw new Error(`${group}/memory.events lacks a memory event count`);
  return events;
}

/** What happened in one run of the command: the events since its start, against those when it started. */
export function runKill(before: MemoryEvents, after: MemoryEvents, ancestorsBefore: readonly (number | null)[], ancestorsAfter: readonly (number | null)[]): KillCause | null {
  return killCause({ oom: after.oom - before.oom, oom_kill: after.oom_kill - before.oom_kill, own_oom: after.own_oom - before.own_oom }, ancestorsBefore, ancestorsAfter);
}

/** Whether a run that ended with `cause` and `status` runs again: only the machine's kill of a command that failed, and only while runs are left. */
export function retriesMachineKill(cause: KillCause | null, run: number, signalled: boolean, status: number): boolean {
  return cause === "machine" && status !== 0 && !signalled && run < MACHINE_KILL_RUNS;
}

/**
 * What admit.ts says of a run the OOM killer killed something in. The command
 * itself was killed only when it ended by SIGKILL; a command that ended by a
 * code outlived a process killed inside it (a test's capped fixture, a step
 * its runner ran again), and that code is its result. `then` is what follows:
 * `again` for a machine kill run once more, `again-stopped` when the command
 * was being stopped, `last` for a second machine kill, `kept` otherwise.
 */
export function killSaying(what: string, cause: KillCause, ended: { code: number | null; signal: NodeJS.Signals | null }, run: number,
  then: "again" | "again-stopped" | "last" | "kept"): string {
  const status = ended.code ?? 128 + (SIGNAL_CODE[ended.signal ?? ""] ?? 1), killed = ended.signal === "SIGKILL";
  const repeat = run > 1 ? "again " : "";
  if (cause === "machine") {
    const head = killed ? `${what} was killed by the machine's OOM killer ${repeat}with no memory limit reached (infrastructure)`
      : `${what} exited ${status} after the machine's OOM killer ${repeat}killed a process inside it with no memory limit reached (infrastructure)`;
    const next = then === "again" ? "it waits its turn and runs once more" : then === "again-stopped" ? "it was being stopped, so it is not run again"
      : then === "last" ? "not retried again" : "it succeeded, so it is not run again";
    return `admit: ${head}; ${next}`;
  }
  return killed
    ? `admit: ${what} was killed by the OOM killer at a memory limit (${cause}); a limit's kill is the command's own, so it is not run again`
    : `admit: ${what} exited ${status}; a process inside it was killed by the OOM killer at a memory limit (${cause}), which the command outlived, so its exit is its own result and it is not run again`;
}

// ---------------------------------------------------------------------------
// Running the command.
// ---------------------------------------------------------------------------

type Ended = { code: number | null; signal: NodeJS.Signals | null };
type OwnedGroup = NonNullable<ReturnType<typeof ownedProcessGroup>>;
const statusOf = (ended: Ended) => ended.code ?? 128 + (SIGNAL_CODE[ended.signal ?? ""] ?? 1);

/** One run of the command in `slice`'s scope, in a process group of its own; resolves when it ends. */
function runOnce(launcher: string, slice: string, scope: string, program: readonly string[], env: NodeJS.ProcessEnv, onStart: (group: OwnedGroup) => void): Promise<Ended> {
  return new Promise((done, fail) => {
    const child = spawn(launcher, ["--user", "--scope", "--quiet", "--collect", "--expand-environment=no", `--slice=${slice}`,
      `--unit=${scope}`, "--", ...program], { stdio: "inherit", env, detached: true });
    child.once("error", fail);
    child.once("exit", (code, signal) => done({ code, signal }));
    // Its group is captured at once, before a fast command can be reaped; it is the only group this signals.
    let group: OwnedGroup | undefined;
    try { group = ownedProcessGroup(child); } catch (error) { fail(error); return; }
    if (group !== undefined) onStart(group);
  });
}

/** Waits for `joint`'s turn and takes it, inside another job: there is no line to wait in. */
async function takeJoint(dir: string, joint: JointAdmission, signal: AbortSignal): Promise<void> {
  for (;;) {
    signal.throwIfAborted();
    const lock = lockLine(dir);
    if (lock !== null) {
      try { if (joint.ready() && joint.acquire()) return; } finally { lock.release(); }
    }
    await new Promise(resolve => setTimeout(resolve, 1000));
  }
}

/** Inside another job: take the CPUs if asked, then become the command.
 * The existing unit carries the handoff unless rankedScopeArgs binds and
 * registers a new scope for a cap or a move to the rank hierarchy. */
async function insideJob(options: Options, file: string, parent: StartedJob,
  forecast: ReturnType<typeof keyForecast>, joint: (JointAdmission & { close(): void }) | undefined): Promise<void> {
  const placement = (() => {
    try { return rankedScopeArgs(options.priority, process.env, options.memoryMax === undefined ? {} : { memoryMax: String(options.memoryMax) }); }
    catch (error) { throw new Refusal(`cannot place the command among the ranks' work: ${(error as Error).message}`, 125); }
  })();
  const launcher = placement === null ? null : locate("systemd-run");
  const slice = placement?.find(arg => arg.startsWith("--slice="))?.slice("--slice=".length);
  if ("cgroup" in parent.measure && placement !== null) {
    const ancestor = basename(parent.measure.cgroup);
    if (slice !== ancestor && !(ancestor.endsWith(".slice") && slice?.startsWith(ancestor.slice(0, -6) + "-"))) {
      joint?.close();
      throw new ParentClaimError(`${JOB_ENV} ${parent.id}: the command's scope would leave the parent measure`);
    }
  }
  const execve = process.execve?.bind(process);
  if (execve === undefined) throw new Refusal(`node ${process.version} cannot become another program (process.execve)`, 125);
  prepareCommandExec();
  if (joint) {
    const waiting = new AbortController();
    const unregister = registerCommandCloser("measurement " + options.what, { cancel: () => waiting.abort(), close: () => { waiting.abort(); } });
    try { await takeJoint(lineDir(), joint, waiting.signal); }
    catch (error) { joint.close(); if (waiting.signal.aborted) return; throw error; }
    finally { unregister(); }
  }
  const caller = rankForOom(options.priority, say);
  const program = invocation(file, options.args);
  let claim;
  try {
    claim = await attachNested(lineDir(), parent.id, { what: options.what, key: options.key, measure: { tree: process.pid }, peakBytes: forecast.peakBytes });
  } catch (error) {
    joint?.close();
    throw error;
  }
  try {
    if (placement !== null) {
      execve(launcher!, ["systemd-run", ...placement, ...scopedInvocation(program, slice, caller)], process.env);
    }
    else execve(program[0]!, [program[0] === "/bin/sh" ? "sh" : options.command, ...program.slice(1)], process.env);
  } catch (error) {
    await claim?.release();
    joint?.close();
    throw new Refusal(`cannot run ${options.command}: ${(error as Error).message}`, 126);
  }
}

async function main(argv: readonly string[]): Promise<number | undefined> {
  if (argv[0] === "--status") { status(argv); return undefined; }
  if (argv[0] === ENTER_RANK) return execInRank(argv.slice(1));
  const options = parse(argv);
  const file = locate(options.command);
  const env = process.env, host = hostObservations(env), dir = lineDir(env);
  const measurement = () => options.measurement && measurementAdmission({ ...options.measurement,
    priority: options.priority, report: say, description: { what: options.what, wallNow: () => host.wallNow() } });
  const forecast = keyForecast(options.key, env, host);
  const parent = env[JOB_ENV];
  if (parent !== undefined) {
    try {
      const inherited = parentClaim(dir, parent);
      if (!inherited.job) throw new ParentClaimError(inherited.reason);
      await insideJob(options, file, inherited.job, forecast, measurement());
      return undefined;
    }
    catch (error) {
      if (error instanceof SameKeyNesting) throw new Refusal(error.message, 125);
      if (!(error instanceof ParentClaimError)) throw error;
      say(`memory: ${options.what}: ${error.message}; waiting in its own line`);
      delete env[JOB_ENV];
      delete env.NTS_TOOLING_SLICE;
    }
  }
  const launcher = locate("systemd-run");
  let owner: string;
  try { owner = requireOwnUnit(); } catch (error) { throw new Refusal(`cannot place the command among the ranks' work: ${(error as Error).message}`, 125); }
  const caller = rankForOom(options.priority, say);
  const waiting = new AbortController();
  let child: OwnedGroup | undefined, signalled = false, slice: string | undefined, sampler: ReturnType<typeof samplePeak> | undefined;
  let id: string | undefined, group: string | undefined;
  let joint: ReturnType<typeof measurement>;
  // The most any run of the command held: each run's sampler ends with it.
  let peak = 0;
  let retired: Promise<void> | undefined, cleaned: Promise<void> | undefined;
  const retire = () => retired ??= (async () => {
    if (sampler) {
      try { peak = Math.max(peak, sampler.stop()); } catch (error) { say(`admit: ${options.key}'s peak was not sampled: ${String(error)}`); }
      await sampler.closed.catch(() => {}); // The sampler reports drain failures at exit.
      peak = Math.max(peak, sampler.current());
      sampler = undefined;
    }
    joint?.close();
    joint = undefined;
  })();
  const forgetDrained = () => {
    if (id !== undefined && (group === undefined || !scopeMayHold(group))) leaveStarted(dir, id);
  };
  const cleanup = () => cleaned ??= (async () => {
    await retire();
    if (slice !== undefined) { const ending = slice; slice = undefined; try { stopToolingSlice(ending); } catch (error) { say(`admit: ${String(error)}`); } }
    forgetDrained();
    if (peak > 0) { const warning = recordJobPeak(options.key, peak, env, host); if (warning) say(`memory: ${options.key}'s peak is not in its history: ${warning}`); }
  })();
  let ended: Promise<unknown> = Promise.resolve();
  const unregister = registerCommandCloser("admission " + options.what, {
    cancel: reason => {
      waiting.abort();
      if (reason.kind !== "signal" || child === undefined) return;
      // The command runs in a group of its own: a signal to this process reaches it only from here.
      signalled = true;
      try { child.signal(reason.signal); } catch (error) { say(`admit: ${options.what}: the signal did not reach its command: ${String(error)}`); }
    },
    close: () => { waiting.abort(); },
    closed: async () => { await ended; await cleanup(); },
  });
  // Every admit.ts in the line takes its turn at the eviction watch: it lasts while any of them does.
  const watch = watchEvictions(dir, host, say);
  const disk = new DiskCapacity({ env, host });
  const written = [process.cwd(), ...[env.TMPDIR, env.CARGO_TARGET_DIR].flatMap(folder => folder ? [resolve(folder)] : []), ...options.writes];
  try {
    // The job's payload inherits the launcher descriptors in this slice.
    // startBoundSlice publishes the new boundary before the payload enters.
    const name = newToolingSlice(false, env, options.priority);
    try { group = startBoundSlice(name, owner, { rank: options.priority, ...(options.memoryMax === undefined ? {} : { max: options.memoryMax }) }); }
    catch (error) { throw new Refusal(`cannot start the command's slice ${name}: ${(error as Error).message}`, 125); }
    slice = name;
    let arrived: number | undefined, retryStatus: number | undefined;
    // Machine OOM kills and evictions so far: each run again keeps its first place in line.
    let kills = 0, evictions = 0;
    for (;;) {
      if (waiting.signal.aborted) return undefined;
      retired = undefined;
      const attempt = newJobId(dir), scope = `nts-job-${randomUUID()}.scope`;
      id = attempt;
      const entry = { ...startedEntry(attempt, { key: options.key, what: options.what }, options.priority, { cgroup: group }, forecast), drain: true as const,
        ...evictableEntry(options.priority, Boolean(options.measurement), evictions, scope, name) };
      const childEnv = { ...env, [JOB_ENV]: attempt, NTS_TOOLING_SLICE: name };
      let start;
      try {
        await disk.admitFolders(written, options.what, { report: say, signal: waiting.signal, reclaims: false });
        joint = measurement();
        start = await admitLive({ rank: options.priority, what: options.what, dir, host, key: options.key, id: attempt, report: say, signal: waiting.signal, forecast,
          commit: start => writeStarted(dir, { ...entry, ...start }), ...(joint ? { joint } : {}), ...(arrived === undefined ? {} : { arrived }) });
      } catch (error) {
        if (waiting.signal.aborted) return undefined;
        if (retryStatus === undefined) throw error;
        say(`admit: ${options.what}: cannot re-admit after ${evictions && !kills ? "an eviction" : "a machine OOM kill"}: ${String(error)}`);
        return retryStatus;
      }
      arrived = start.arrived;
      sampler = samplePeak({ cgroup: group }, options.key, env, say, { dir, id: attempt });
      let before: MemoryEvents | null = null;
      try { before = cgroupEvents(host, group); }
      catch (error) { say(`admit: ${options.what}: its memory events could not be read, so no kill will be named: ${String(error)}`); }
      const ancestorsBefore = ancestorOoms(host, group);
      const program = scopedInvocation(invocation(file, options.args), name, caller);
      const runFrom = host.now();
      const running = runOnce(launcher, name, scope, program, childEnv, group => { child = group; });
      ended = running.catch(() => {});
      let result: Ended;
      try { result = await running; }
      catch (error) { throw new Refusal(`cannot run ${options.command}: ${(error as Error).message}`, 126); }
      finally { child = undefined; }
      const evicted = takeEviction(dir, attempt, result.signal) && !signalled;
      let cause: KillCause | null = null;
      if (!evicted && before !== null) try { cause = runKill(before, cgroupEvents(host, group), ancestorsBefore, ancestorOoms(host, group)); }
      catch (error) { say(`admit: ${options.what}: its memory events could not be read, so no kill is named: ${String(error)}`); }
      // Every run's time, so the share of job time evictions throw away can be measured.
      appendLog(dir, { kind: "job-run", id: attempt, key: options.key, what: options.what, rank: options.priority, run_s: (host.now() - runFrom) / 1000,
        status: statusOf(result), end: evicted ? "evicted" : cause === null ? "exit" : `oom-${cause}` }, say);
      // The eviction watch's kill: no failure, and the command waits its turn again in its first place.
      if (evicted) {
        evictions++;
        try { await waitForEmptyCgroup(() => populated(group!)); }
        catch (error) {
          say(`admit: ${options.what} was evicted to free memory, but its slice did not empty (${String(error)}); not run again`);
          return statusOf(result);
        }
        say(`admit: ${options.what} was evicted to free memory (${evictions} of ${EVICTIONS_MAX}); it waits its turn and runs again`
          + (evictions >= EVICTIONS_MAX ? ", and is not evicted again" : ""));
        await retire();
        forgetDrained();
        retryStatus = statusOf(result);
        continue;
      }
      // A command that succeeded keeps its result: whatever was killed inside it did not decide it.
      if (cause === "machine" && statusOf(result) !== 0) {
        const run = ++kills, retry = retriesMachineKill(cause, run, signalled, statusOf(result));
        appendLog(dir, { kind: "oom-retry", id, key: options.key, what: options.what, rank: options.priority, run, retried: retry,
          status: statusOf(result), cgroup: group }, say);
        if (!retry) {
          say(killSaying(options.what, cause, result, run, signalled ? "again-stopped" : "last"));
          return statusOf(result);
        }
        try { await waitForEmptyCgroup(() => populated(group!)); }
        catch (error) {
          say(`admit: ${options.what} was killed by the machine's OOM killer with no memory limit reached (infrastructure), but its slice did not empty (${String(error)}); not run again`);
          return statusOf(result);
        }
        say(killSaying(options.what, cause, result, run, "again"));
        await retire();
        forgetDrained();
        retryStatus = statusOf(result);
        continue;
      }
      if (cause !== null) say(killSaying(options.what, cause, result, kills + 1, "kept"));
      return statusOf(result);
    }
  } finally {
    watch.stop();
    try { await cleanup(); } finally { unregister(); }
  }
}

// ---------------------------------------------------------------------------
// --status.
// ---------------------------------------------------------------------------

// Bump this version whenever a serialized field is added, removed or retyped.
const LINE_STATUS_VERSION = 15;

export type LineStatus = {
  version: typeof LINE_STATUS_VERSION; kind: "memory"; at: string; line_dir: string;
  machine: { total_bytes: number; available_bytes: number };
  /**
   * The waiters, each at its place's arrival (`arrived`, an ISO time): a job
   * that resumes after its disk wait keeps its job's arrival and names the
   * job (`resumes`, null for any other). Version 11 added both. `waited_s`
   * counts from when the waiter itself entered the line.
   */
  line: { id: string; what: string; rank: Priority; pid: number; arrived: string; waited_s: number; resumes: string | null }[];
  measurement_waiting: { id: string; what: string; rank: Priority; pid: number; waited_s: number | null }[];
  /**
   * The jobs and builds that wait for disk (disk-capacity.ts's `diskWaits`):
   * the disk by its floor's mount, and its free bytes as the waiter last read
   * them. Version 15 added it.
   */
  disk_waiting: { id: string; what: string; pid: number; waited_s: number; disk: string; free_bytes: number; floor_bytes: number }[];
  started: { id: string; what: string; rank: Priority; key: string | null; owner_pid: number; since: string; charge_bytes: number | null; peak_bytes: number | null;
    /** The growth still to come a start counts for it now (live-admission.ts's `countedJobGrowth`). Version 13 removed `nested_excess_bytes`. */
    sampled_peak_bytes: number | null; to_come_bytes: number;
    /** The keys whose peak came from another tree's history, by the histories it came from; null when every peak is its own. */
    borrowed: Readonly<Record<string, readonly string[]>> | null;
    /**
     * A gate run's largest step's part of its growth still to come, and a
     * nested run's figure that decided it (live-admission.ts's `parts` and
     * `decided`); null for any other job. Version 8 added both.
     */
    largest_part: GrowthPart | null; decided: NestedDecision | null;
    /**
     * Its disk pause while one holds back its growth (live-admission.ts's
     * `diskPauseHook`): the wait, since when, and the growth it holds back,
     * which `to_come_bytes` then is too; null otherwise. Version 11 added it.
     */
    disk_pause: { what: string; since: string; held_bytes: number } | null }[];
  /** Version 13 removed `rust_test_forecast_misses`. */
  oom_retries: Record<string, unknown>[];
  /**
   * The job peaks kept in a history the line names that are above the
   * machine's memory (step-scheduling.ts's `impossiblePeaks`): forecasts
   * ignore them, and a record refuses a new one. Version 12 added it.
   */
  impossible_peaks: { history: string; key: string; peak_bytes: number }[];
  /**
   * The landing slice's memory.low (null when it cannot be read, with why),
   * whether the landing service is checking a change (null for a line other
   * than the machine's, whose landing it is not), and whether the protection
   * is raised while it checks nothing. While the service is idle, `raised`
   * names every layer that holds a nonzero MemoryLow on the parent or landing
   * slice (landing-protection.ts: the manager, both control drop-ins, the
   * active slices' kernel memory.low), `layers_unread` what could not be
   * read, and `last_wake` the line's last wake of the landing service to
   * release it (release-wake.ts). Version 6 added `raised`, `layers_unread`
   * and `last_wake`, in place of version 5's `drop_ins` and `drop_in_error`.
   */
  landing_protection: { bytes: number | null; checking: boolean | null; stale: boolean; unread: string | null;
    raised?: ProtectionLayer[]; layers_unread?: string; last_wake?: ReleaseWake };
  /** Version 14 removed `landing_forecast`: a landing's start counts its young jobs' growth, as every rank's does. */
  holders: MemoryHolders | { unavailable: string };
};

/** Read the admission status envelope before using any of its payload fields. */
export function parseLineStatus(input: string): LineStatus {
  const value: unknown = JSON.parse(input);
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    throw new Error("admit status JSON must be an object");
  }
  const version = "version" in value ? value.version : undefined;
  if (version !== LINE_STATUS_VERSION) {
    throw new Error(`admit status JSON version ${JSON.stringify(version) ?? "missing"} is unsupported (expected ${LINE_STATUS_VERSION})`);
  }
  if (!("kind" in value) || value.kind !== "memory") {
    throw new Error('admit status JSON requires kind "memory"');
  }
  return value as LineStatus;
}

/**
 * The landing's kernel protection beside what the landing service is doing:
 * the service raises it while a change is checked (`checking.json` in its
 * home) and releases it otherwise, so a raise in any layer with nothing
 * checked is stale. `landingHome` is null for a line other than the
 * machine's (a fixture's, a measured run's), which reads no landing service's
 * state; `show` is the manager the layers are read from.
 */
export function landingProtectionStatus(host: Pick<HostObservations, "ownCgroup" | "cgroupChildren" | "cgroupMemoryLow">,
  landingHome: string | null, env: NodeJS.ProcessEnv, show: ManagerShow): LineStatus["landing_protection"] {
  const checking = landingHome === null ? null : existsSync(join(landingHome, "checking.json"));
  let bytes: number | null = null, unread: string | null = null;
  try {
    bytes = landingKernelProtection(host);
  } catch (error) {
    unread = error instanceof Error ? error.message : String(error);
  }
  const wake = landingHome === null ? null : lastReleaseWake(landingHome);
  const status = { bytes, checking, stale: checking === false && bytes !== null && bytes > 0, unread, ...(wake ? { last_wake: wake } : {}) };
  if (checking !== false) return status;
  const layers = landingProtectionLayers(host, env, protectedGroups(host), show);
  return { ...status, stale: status.stale || layers.raised.length > 0,
    ...(layers.raised.length ? { raised: layers.raised } : {}), ...(layers.unread.length ? { layers_unread: layers.unread.join("; ") } : {}) };
}

/** The line, its started jobs, the last day's OOM retries, the landing's protection and who holds the machine's memory. */
export function lineStatus(env: NodeJS.ProcessEnv = process.env, landingHome: string | null = lineDir(env) === LINE_DIR ? LANDING_HOME : null): LineStatus {
  const host = hostObservations(env), dir = lineDir(env), now = host.wallNow();
  const lastDay = now - 24 * 3_600_000;
  const started = readStarted(dir).map(job => {
    let charge: number | null = null;
    try { charge = jobCharge(job.measure, host); } catch { /* gone as it was read */ }
    return { job, charge };
  });
  let holders: LineStatus["holders"];
  try {
    const jobs: HeldJob[] = started.map(({ job, charge }) => ({ id: job.id, what: job.what, priority: job.rank,
      parts: [{ group: "cgroup" in job.measure ? job.measure.cgroup : null, bytes: charge ?? 0 }] }));
    holders = memoryHolders(host, jobs);
  } catch (error) { holders = { unavailable: error instanceof Error ? error.message : String(error) }; }
  const machine = host.memory();
  const line = readLine(dir, alive).map(waiter => ({ id: waiter.id, what: waiter.what, rank: waiter.rank, pid: waiter.pid, arrived: new Date(waiter.arrived).toISOString(),
    waited_s: Math.max(0, (now - enteredAt(waiter)) / 1000), resumes: waiter.resumes ?? null }));
  const memoryWaiters = new Set(line.map(waiter => waiter.pid));
  return { version: LINE_STATUS_VERSION, kind: "memory", at: new Date(now).toISOString(), line_dir: dir,
    machine: { total_bytes: machine.totalBytes, available_bytes: machine.availableBytes },
    line,
    measurement_waiting: measurementWaiters(dir).filter(ticket => !memoryWaiters.has(ticket.owner.pid)).map(ticket => ({
      id: ticket.id, what: ticket.what ?? "measurement", rank: ticket.priority, pid: ticket.owner.pid,
      waited_s: ticket.arrived === undefined ? null : Math.max(0, (now - ticket.arrived) / 1000) })),
    disk_waiting: new DiskCapacity({ env, host }).diskWaits().map(wait => ({ id: wait.id, what: wait.what, pid: wait.pid,
      waited_s: Math.max(0, (now - Date.parse(wait.since)) / 1000), disk: wait.anchor ?? wait.mount ?? wait.path, free_bytes: wait.freeBytes, floor_bytes: wait.floorBytes })),
    started: started.map(({ job, charge }) => {
      const bytes = countedJobGrowth(job, host, charge ?? 0), pause = readDiskPauses(dir, job.id)[0];
      return { id: job.id, what: job.what, rank: job.rank, key: job.key, owner_pid: job.owner.pid, since: job.since,
        charge_bytes: charge, peak_bytes: job.peakBytes, sampled_peak_bytes: job.sampledPeak ?? null, to_come_bytes: bytes,
        borrowed: job.borrowed ?? null, largest_part: largestPart(job.parts) ?? null, decided: job.decided ?? null,
        disk_pause: pause ? { what: pause.what, since: pause.since, held_bytes: bytes } : null };
    }),
    oom_retries: recentOomRetries(dir, lastDay),
    impossible_peaks: impossiblePeaks(sharedHistories(dir), machine.totalBytes).map(({ history, key, peak }) => ({ history, key, peak_bytes: peak })),
    landing_protection: landingProtectionStatus(host, landingHome, env, userManagerShow),
    holders };
}

export function describeProtection(protection: LineStatus["landing_protection"]): string {
  const { bytes, checking, stale, unread, last_wake: wake } = protection;
  const kernel = stale ? `${bytes ? `${gib(bytes)} ` : ""}raised with no landing running, until the landing service, which the line wakes, releases it${bytes === null ? `. Kernel unread: ${unread}` : ""}`
    : bytes === null ? `unread: ${unread}`
    : bytes > 0 ? `${gib(bytes)}${checking ? ", a landing is checking" : ""}`
    : `none in the landing slice${checking ? " (a landing is checking unprotected)" : ""}`;
  const layers = (protection.raised ?? []).map(describeLayer);
  if (protection.layers_unread) layers.push(`layers unread: ${protection.layers_unread}`);
  const woken = wake ? `. Last release wake ${wake.at} by pid ${wake.by.pid} (${wake.by.what}): ${wake.outcome}` : "";
  return `  landing protection: ${kernel}${layers.length ? `. ${layers.join(", ")}` : ""}${woken}`;
}

/** The status as a person reads it. */
export function describeStatus(status: LineStatus): string {
  const clock = (iso: string) => iso.slice(11, 19);
  const lines = [
    `machine line ${status.line_dir} at ${status.at}`,
    `  machine: ${gib(status.machine.total_bytes)}, ${gib(status.machine.available_bytes)} available`,
    `  waiting (${status.line.length})${status.line.length ? ":" : ": none"}`,
    ...status.line.map((waiter, at) => `    ${String(at + 1).padStart(2)}. ${waiter.rank.padEnd(RANK_WIDTH)} waited ${Math.round(waiter.waited_s)} s  pid ${waiter.pid}  ${waiter.what}`
      + (waiter.resumes === null ? "" : `  (resumes ${waiter.resumes} after its disk wait, at its arrival ${clock(waiter.arrived)})`)),
    `  waiting for measurement CPUs (${status.measurement_waiting.length})${status.measurement_waiting.length ? ":" : ": none"}`,
    ...status.measurement_waiting.map(waiter => `    ${waiter.rank.padEnd(RANK_WIDTH)} ${waiter.waited_s === null ? "" : `waited ${Math.round(waiter.waited_s)} s  `}pid ${waiter.pid}  ${waiter.what}`),
    `  waiting for disk (${status.disk_waiting.length})${status.disk_waiting.length ? ":" : ": none"}`,
    ...status.disk_waiting.map(waiter => `    ${waiter.disk}: ${gib(waiter.free_bytes)} free, below its ${gib(waiter.floor_bytes)} floor  waited ${Math.round(waiter.waited_s)} s  pid ${waiter.pid}  ${waiter.what}`),
    `  started (${status.started.length})${status.started.length ? ":" : ": none"}`,
    ...status.started.flatMap(job => [`    ${job.rank.padEnd(RANK_WIDTH)} holds ${job.charge_bytes === null ? "?" : gib(job.charge_bytes)}, `
      + `${job.peak_bytes === null ? "unmeasured" : `peak ${gib(job.peak_bytes)}`}${job.sampled_peak_bytes === null ? "" : `, held ${gib(job.sampled_peak_bytes)} at most so far`}, `
      + `${job.disk_pause ? `waits for disk: ${job.disk_pause.what} since ${clock(job.disk_pause.since)}; its ${gib(job.disk_pause.held_bytes)} held back` : `${gib(job.to_come_bytes)} to come`}${growthDetail({ ...(job.largest_part ? { part: job.largest_part } : {}), ...(job.decided ? { decided: job.decided } : {}) })}  pid ${job.owner_pid}  since ${clock(job.since)}  ${job.what}`,
      ...Object.entries(job.borrowed ?? {}).map(([key, files]) => `      ${key}: peak from ${files.join(", ")}`)]),
    `  OOM retries in the last day (${status.oom_retries.length})${status.oom_retries.length ? ":" : ": none"}`,
    ...status.oom_retries.map(row => `    ${String(row.at).slice(0, 19)}  run ${String(row.run)}  ${row.retried ? "ran again" : "not run again"}  status ${String(row.status)}  ${String(row.what)}`),
    `  impossible peaks ignored (above the machine's ${gib(status.machine.total_bytes)}) (${status.impossible_peaks.length})${status.impossible_peaks.length ? ":" : ": none"}`,
    ...status.impossible_peaks.map(row => `    ${row.key} ${gib(row.peak_bytes)} in ${row.history}`),
    describeProtection(status.landing_protection),
    ...("unavailable" in status.holders ? [`  held now: unavailable: ${status.holders.unavailable}`] : describeHolderRows(status.holders)),
  ];
  return lines.join("\n") + "\n";
}

function status(argv: readonly string[]): void {
  const extra = argv.filter(arg => arg !== "--status" && arg !== "--json");
  if (extra.length) throw new Refusal(`--status takes only --json, not ${extra.join(" ")}`, 125, true);
  const state = lineStatus();
  // To fd 1 itself, as `say` writes fd 2: a status reader may be a pipe.
  writeSync(1, argv.includes("--json") ? `${JSON.stringify(state, null, 2)}\n` : describeStatus(state));
}

runAsCommand(import.meta.url, async () => {
  // A waiting admit.ts holds the line's place for minutes to hours: it runs lean (lean-process.ts).
  leanProcess(import.meta.url, [...LEAN_FLAGS, ...ADMIT_HEAP_FLAGS]);
  try { return await main(process.argv.slice(2)); }
  catch (error: unknown) {
    say(`${error instanceof MeasurementBusy ? "" : "admit: "}${error instanceof Error ? error.message : String(error)}`);
    if (error instanceof Refusal && error.usage) say(USAGE);
    return error instanceof Refusal || error instanceof MeasurementBusy ? error.status : 125;
  }
});
