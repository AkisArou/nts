import {runAsCommand} from "../differential/command-entry/main.ts";
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { countDriver, parseSettling, type Settling } from "./count-driver.ts";
import { COUNTED_AT_VARIABLE, parseCountedAt, type CountedAt, type SettleHost, type SettleSpec } from "./count-settle.ts";
import { hostObservations } from "../gate/host-observations.ts";
import {activeCommand, COMMAND_IDLE_GUARD_MS, COMPILE_CPU_BOUND_SECONDS} from "../gate/active-command.ts";
import {ToolingInstrumentError, publishToolingFailure} from "../gate/step-result.ts";
import { readFileSync, readdirSync, writeFileSync, mkdirSync, existsSync, rmSync } from "node:fs";
import { join, dirname, resolve, isAbsolute } from "node:path";

import { pinnedComparators, sha256, type Pins } from "./comparator-pins.ts";
import { typedTimer } from "./typed-timer.ts";
import { absent } from "./run-producers.ts";
import { COMPARATORS, SESSION_COLUMNS, type Cell, type Comparator, type Json } from "./run-record.ts";
import { buildLauncher, launchEnvironment, launchSitting, type Launcher } from "./launcher.ts";
import { gitArguments } from "../gate/git-arguments/main.ts";
import { requireCoveredDepInfo, requireSourceDigest } from "./source-identity.ts";
import { LAUNCH_COUNT, LAUNCH_KIND, LAUNCH_WARMUPS, launchCell, launchSummary } from "./launch-cell.ts";
import { executableSize, sizeToolchain, verifySizeArtifacts, type SizeObservation } from "./executable-size.ts";
import { EXECUTABLE_SIZE_KIND } from "./executable-size-cell.ts";
import { readLaunchMarker } from "./launch-marker.ts";
import { PEAK_RSS_KIND, peakRssCell, type Sized } from "./peak-rss-cell.ts";
import { admitJob } from "../gate/job-admission.ts";
import { comparatorWorkspace, readComparatorSources, scriptcProject, workspacePath, type ComparatorWorkspace } from "./comparator-workspace.ts";
type Receipt = {
  command: string[];
  cwd: string;
  startedAt: string;
  finishedAt: string;
  status: number | null;
  signal: string | null;
  timeout?: string;
  supervision?: string;
  stdout: string;
  stderr: string;
  wallNanoseconds: number;
  cpu5: Json;
};
/**
 * A row's host cells. In count mode `oracle` is node's checksum from one
 * uncounted run of the same entry and input: the answer every column is
 * held to, kept apart from node's own count, which load can leave without
 * a count (tooling/bench/README.md, "Counting mode").
 */
export type Hosts = { cells: Record<Comparator, Cell>; oracle?: Cell; provenance: Json };
function cpu5(): number[] {
  const line = readFileSync("/proc/stat", "utf8")
    .split("\n")
    .find((l) => l.startsWith("cpu5 "));
  assert.ok(line, "missing sibling accounting");
  const values = line.trim().split(/\s+/).slice(1, 9).map(Number);
  assert.ok(values.length === 8 && values.every(Number.isSafeInteger));
  return values;
}
function delta(a: number[], b: number[]): Json {
  const ticks = b.map((v, i) => v - a[i]);
  assert.ok(ticks.every((v) => v >= 0));
  return { ticks, userTicks: ticks[0], niceTicks: ticks[1], clockTicksPerSecond: 100 };
}
function cpulist(value: string): Set<number> {
  assert.match(value, /^\d+(?:-\d+)?(?:,\d+(?:-\d+)?)*$/);
  const set = new Set<number>();
  for (const part of value.split(",")) {
    const [a, b = a] = part.split("-").map(Number);
    assert.ok(b >= a && b - a < 1024);
    for (let i = a; i <= b; i++) set.add(i);
  }
  return set;
}
function affinity(timed: boolean): string {
  const allowed = /^Cpus_allowed_list:\s*(\S+)/m.exec(readFileSync("/proc/self/status", "utf8"));
  assert.ok(allowed, "missing inherited affinity");
  const inherited = cpulist(allowed[1]);
  if (timed && process.env.NTS_BENCH_CPUS) {
    const desired = cpulist(process.env.NTS_BENCH_CPUS);
    assert.deepEqual([...desired], [4], "official measurements require CPU 4");
    return "4";
  }
  const selected = [...inherited].filter((c) => c !== 4 && c !== 5);
  assert.ok(selected.length, "no unreserved inherited CPUs");
  return selected.join(",");
}
type BuildBudget = { elapsedMs: number; idleMs: number };
type BuildOptions = {
  extra?: Record<string, string>;
  budget?: BuildBudget;
  supervise?: typeof activeCommand;
};

/** Untimed compiler and linker work uses the same per-process policy as native builds. */
export async function buildCommand(program: string, args: string[], cwd: string,
  { extra, budget, supervise = activeCommand }: BuildOptions = {}): Promise<Receipt> {
  const command = ["taskset", "-c", affinity(false), program, ...args];
  const startedAt = new Date().toISOString(), began = process.hrtime.bigint(), before = cpu5();
  const env = {...process.env, ...extra};
  delete env.NTS_BENCH_STARTUP;
  for (const key of Object.keys(env)) if (key.startsWith("NTS_BENCH_COUNT_")) delete env[key];
  // The signal lets the command owner stop and join the whole build group.
  // An RPC worker waiting for its peer uses no CPU, and activity elsewhere
  // in the group can keep renewing the idle guard.
  const deadline = budget && AbortSignal.timeout(budget.elapsedMs);
  const result = await supervise(command[0], command.slice(1), {
    cwd, env, eachProcessCpuSeconds: COMPILE_CPU_BOUND_SECONDS,
    ...(budget && { signal: deadline, idleMs: budget.idleMs, reportLiveness: false as const }),
  });
  if(result.error) {
    const error=new ToolingInstrumentError("tooling-setup", `benchmark build not measured: ${result.error.message}`);
    publishToolingFailure(error,env);throw error;
  }
  const supervision = result.hung ?? result.runaway;
  if (supervision && !budget)
    throw new ToolingInstrumentError("tooling-setup", `benchmark build not measured: ${supervision}`);
  let timeout = result.timeout;
  if (budget && !timeout) {
    if (result.hung) timeout = `inactivity bound of ${budget.idleMs / 1000} s reached`;
    else if (result.runaway) timeout = result.runaway;
    else if (deadline?.aborted && result.signal === "SIGKILL")
      timeout = `elapsed bound of ${budget.elapsedMs / 1000} s reached`;
  }
  return {command, cwd, startedAt, finishedAt: new Date().toISOString(), status: result.status,
    signal: result.signal, ...(timeout ? {timeout} : {}), ...(supervision ? {supervision} : {}),
    stdout: result.stdout, stderr: result.stderr, wallNanoseconds: Number(process.hrtime.bigint()-began), cpu5: delta(before,cpu5())};
}
/** One comparator run on `cpus` under the timed runs' wall and CPU bounds, with
 * the startup protocol and counting variables only as `extra` sets them. */
async function bounded(
  program: string,
  args: string[],
  cwd: string,
  cpus: string,
  extra: Record<string, string>,
): Promise<Receipt> {
  const command = [
    "timeout",
    "--kill-after=10s",
    "180s",
    "prlimit",
    "--cpu=120:125",
    "--core=0:0",
    "--",
    "taskset",
    "-c",
    cpus,
    program,
    ...args,
  ];
  const startedAt = new Date().toISOString(),
    began = process.hrtime.bigint(),
    before = cpu5();
  let stdout = "",
    stderr = "";
  const env = { ...process.env };
  delete env.NTS_BENCH_STARTUP;
  for (const key of Object.keys(env)) if (key.startsWith("NTS_BENCH_COUNT_")) delete env[key];
  Object.assign(env, extra);
  const child = spawn(command[0], command.slice(1), {
    cwd,
    env,
    stdio: ["ignore", "pipe", "pipe"],
  });
  child.stdout.on("data", (b) => (stdout += b));
  child.stderr.on("data", (b) => (stderr += b));
  return await new Promise((done, reject) => {
    child.on("error", reject);
    child.on("close", (status, signal) =>
      done({
        command,
        cwd,
        startedAt,
        finishedAt: new Date().toISOString(),
        status,
        signal,
        stdout,
        stderr,
        wallNanoseconds: Number(process.hrtime.bigint() - began),
        cpu5: delta(before, cpu5()),
      }),
    );
  });
}
export function parseMeasurement(
  receipt: Receipt,
  expected: string | null,
): { ns: number; checksum: string } | Cell {
  if (receipt.status !== 0)
    return absent(
      receipt.signal === "SIGXCPU"
        ? "OVER_BUDGET"
        : receipt.status === 124
          ? "TIMED_OUT"
          : "ABORTED",
      receipt.signal === "SIGXCPU"
        ? "Over 120 s CPU budget (SIGXCPU)"
        : receipt.stderr.trim() || "Comparator terminated",
      receipt,
    );
  const m = /^([0-9]+(?:\.[0-9]+)?)\s+([a-f0-9]{16})\s*$/.exec(receipt.stdout.trim());
  if (!m || !Number.isFinite(Number(m[1])) || Number(m[1]) <= 0)
    return absent("INVALID", "Comparator returned malformed timing/checksum output", receipt);
  if (expected !== null && m[2] !== expected)
    return absent("INVALID", "Checksum disagreement; no timing accepted", { ...receipt, expected });
  return { ns: Number(m[1]), checksum: m[2] };
}
/** What the count driver gave a counted host column: its net count, or the
 * error that left it without one. */
export type CountOutcome = Awaited<ReturnType<typeof countDriver>> | Error;
/**
 * A counted host column's cell, held to the oracle's checksum. A count the
 * driver could not take (a JIT's own threads can leave the empty bracket at
 * or above the work bracket under load) is INVALID with calibration
 * "failed": informational, since the row's oracle is node's uncounted run.
 */
export function countedCell(outcome: CountOutcome, expected: string, build: Receipt | null): Cell {
  if (outcome instanceof Error)
    return absent("INVALID", "count failed: " + outcome.message, { build, calibration: "failed" } as unknown as Json);
  const { calibration, counted, instructions, drift, brackets, instrument } = outcome;
  const details = (extra: Record<string, unknown>) =>
    ({ brackets, build, instrument, calibration, counted, drift, ...extra }) as unknown as Json;
  if (counted.checksum !== expected)
    return absent("INVALID", "Checksum disagreement; no count accepted", details({ expected }));
  return {
    status: "OK",
    nanoseconds: counted.nsPerOp,
    spread: 1,
    checksum: counted.checksum,
    verified: true,
    reason: null,
    instructions,
    counted_reps: counted.n,
    details: details({}),
  };
}
/** The canonical timer, typed, with the startup hook both throughput timers share. */
export function projectedTimer(canonical: string): string {
  let projected = typedTimer(canonical);
  // The startup arm calls the same body once, before warmup/timing. No hook is inside a timed loop.
  // One hook for both timers; a promised workload's call is awaited.
  const startup = (wait: string) =>
    `\n  if (process.env.NTS_BENCH_STARTUP === "1") { const began = process.hrtime.bigint(); const value = ${wait}run(); process.stdout.write(String(Math.max(1, Number(process.hrtime.bigint() - began))) + " " + checksumBits(value) + "\\n"); return; }`;
  for (const [signature, wait] of [
    ["export function measure(run: () => number): void {", ""],
    ["export async function measureAsync(run: () => Promise<number>): Promise<void> {", "await "],
  ] as const) {
    assert.ok(projected.includes(signature), "canonical timer changed: " + signature);
    projected = projected.replace(signature, signature + startup(wait));
  }
  return projected;
}
/** Counted runs (--count): fixed work under perf's FIFO bracket, off the
 * measurement CPUs and without the lock. The bracket protocol is the common
 * drivers' own (bench.mjs), spawned here as the layouts adapters spawn it. */
const COUNTING = process.env.NTS_BENCH_COUNT === "1";
const COUNT_CPU = process.env.NTS_BENCH_COUNT_CPU ?? "";
const COUNT_OUT = process.env.NTS_BENCH_COUNT_OUT ?? "";
/**
 * The row's AOT reference (count-driver.ts, Settling), which nts-bench names
 * when one of the row's AOT columns counted: node, Bun JIT and Bun AOT run a
 * JIT and settle against it; ScriptC is compiled ahead of time and does not.
 */
const COUNT_REFERENCE = process.env.NTS_BENCH_COUNT_REFERENCE;
/**
 * Where a count's JIT columns keep their settle points (count-settle.ts),
 * and the host capability their identities observe (its CPU model). The
 * store is the folder nts-bench names under its build directory; the entry
 * builds the host once and hands it here, so an import reads no machine.
 */
export type CountSettle = { store: string; host: SettleHost; counted_at: CountedAt };
export function countSettle(host: SettleHost, env: NodeJS.ProcessEnv = process.env): CountSettle | undefined {
  const store = env.NTS_BENCH_COUNT_SETTLE_STORE;
  if (store === undefined) return undefined;
  outsideWorkspace(store, "the settle store");
  const countedAt = env[COUNTED_AT_VARIABLE];
  if (countedAt === undefined) throw new Error(`a count with a settle store names the commit it ran at in ${COUNTED_AT_VARIABLE}`);
  return { store, host, counted_at: parseCountedAt(countedAt) };
}
/**
 * A JIT host column's identity beyond its program's bytes: the row's whole
 * comparator workspace, which holds every source, the generated entry, the
 * projected timer and the configuration the engine reads, with the checkout
 * and build directory abstracted.
 */
export type HostIdentity = { row: string; column: Comparator; root: string };
function settleOf(identity: HostIdentity, cwd: string, settle: CountSettle): { spec: SettleSpec; host: SettleHost } {
  return { spec: { store: settle.store, row: identity.row, column: identity.column, files: { workspace: cwd }, paths: { root: identity.root, out: COUNT_OUT }, counted_at: settle.counted_at }, host: settle.host };
}
type Engine = "jit" | "aot";
const settlingOf = (engine: Engine): Settling =>
  parseSettling(engine === "aot" ? "aot" : COUNT_REFERENCE === undefined ? "jit" : `jit=${COUNT_REFERENCE}`);
/** A path handed to a child that runs from the row's workspace must not depend on this process's cwd. */
function outsideWorkspace(path: string, what: string): void {
  assert.ok(isAbsolute(path), `${what} must be absolute, since comparators run from their workspace: ${path}`);
}
async function executeCounted(program:string,args:string[],cwd:string,label:string,engine:Engine,identity:HostIdentity|null,settled:CountSettle|undefined){
  assert.match(COUNT_CPU,/^\d+$/,"counted runs name their CPU");
  assert.ok(COUNT_OUT,"counted runs name their output directory");
  outsideWorkspace(COUNT_OUT,"the count output directory");
  assert.equal(identity === null, engine === "aot", "a JIT host column, and only one, declares its identity");
  const settle = identity === null || settled === undefined ? undefined : settleOf(identity, cwd, settled);
  return countDriver({program,args,cwd,folder:join(COUNT_OUT,"count",label),cpu:Number(COUNT_CPU),env:process.env,settling:settlingOf(engine),settle});
}
async function measure(
  program: string,
  args: string[],
  cwd: string,
  expected: string | null,
  build: Receipt | null,
  countedLabel: string,
  cold: Cold | null,
  engine: Engine,
  identity: HostIdentity | null,
  settle: CountSettle | undefined,
): Promise<Cell> {
  if (COUNTING) {
    assert.ok(expected !== null, "a counted host column is held to the node oracle's checksum");
    const outcome = await executeCounted(program, args, cwd, countedLabel, engine, identity, settle)
      .catch((error: unknown) => error instanceof Error ? error : new Error(String(error)));
    return countedCell(outcome, expected, build);
  }
  const attempts: Receipt[] = [],
    numbers: { ns: number; checksum: string }[] = [];
  for (let i = 0; i < 5; i++) {
    const receipt = await bounded(program, args, cwd, affinity(true), {});
    attempts.push(receipt);
    const measured = parseMeasurement(receipt, expected ?? numbers[0]?.checksum ?? null);
    if ("status" in measured)
      return {
        ...measured,
        details: { attempts: attempts as unknown as Json, build: build as unknown as Json },
      };
    numbers.push(measured);
  }
  const times = numbers.map((v) => v.ns),
    nanoseconds = Math.min(...times),
    checksum = numbers[0].checksum;
  const startup = cold ? await coldStartup(cold, program, args, checksum, countedLabel) : null;
  return {
    status: "OK",
    nanoseconds,
    spread: Math.max(...times) / nanoseconds,
    checksum,
    verified: true,
    reason: null,
    details: {
      attempts: attempts as unknown as Json,
      build: build as unknown as Json,
      ...(startup ? { coldStartup: startup } : {}),
    },
  };
}
/**
 * A count's checksum oracle: node runs the row's entry and input once by the
 * startup protocol, uncounted, and its first call's checksum is what every
 * counted column is held to (the counted brackets print the same first call,
 * bench.mjs `measure`). No count decides the answer: node's own count, when
 * taken, is informational, and load cannot cost a row its oracle. It runs
 * where untimed work runs, never on the measurement CPUs, under the timed
 * runs' bounds. Its `nanoseconds` is that one cold call, not a warm per-op
 * time, and no count cell reads it.
 */
export async function oracleRun(program: string, args: string[], cwd: string): Promise<Cell> {
  const receipt = await bounded(program, args, cwd, affinity(false), { NTS_BENCH_STARTUP: "1" });
  const measured = parseMeasurement(receipt, null);
  if ("status" in measured) return measured;
  return {
    status: "OK",
    nanoseconds: measured.ns,
    spread: 1,
    checksum: measured.checksum,
    verified: true,
    reason: null,
    details: { oracle: "startup-protocol single call, uncounted", attempts: [receipt] as unknown as Json },
  };
}
/** Where a throughput cell's cold-startup arm launches: the one launch timer, one launch, the row's cwd. */
export type Cold = { launcher: Launcher; directory: string; cwd: string };
/**
 * Process launch through the first completed workload, separate from warm
 * throughput: the same body once, before any warm-up, timed by the one
 * launch timer. Details only; it decides no verdict, and its protocol names
 * what it can be compared with (launch-cell.ts).
 */
export async function coldStartup(cold: Cold, program: string, args: string[], checksum: string, label: string): Promise<Json> {
  const directory = join(cold.directory, label);
  const environment = launchEnvironment(directory, { NTS_BENCH_STARTUP: "1" });
  const sitting = await launchSitting({ launcher: cold.launcher, ...launchCpu(), cwd: cold.cwd, environment,
    columns: [{ label, argv: [program, ...args] }], warmups: 0, launches: 1, out: join(directory, "sitting") });
  const column = sitting.columns[0]!, launch = column.details.launches[0]!;
  const printed = /^([0-9]+(?:\.[0-9]+)?)\s+([a-f0-9]{16})\s*$/.exec(column.stdout.trim());
  return {
    protocol: sitting.protocol,
    kind: "process launch through first completed workload, separate from warm throughput",
    wallNanoseconds: launch.wallNanoseconds,
    status: launch.timedOut ? "TIMED_OUT" : launch.status !== 0 ? "ABORTED" : printed?.[2] === checksum ? "OK" : "INVALID",
    launch: launch as unknown as Json,
    argv: [program, ...args],
    environmentSha256: sitting.environmentSha256,
    launcherSha256: sitting.launcherSha256,
  };
}
/**
 * The one CPU a launch sitting pins to, and the sibling whose ticks it
 * records: 4 and 5 under the measurement lock; else the first CPU a build may
 * use, with no sibling to watch.
 */
export function launchCpu(): { cpu: number; sibling: number | null } {
  const cpus = affinity(true);
  return cpus === "4" && process.env.NTS_BENCH_CPUS ? { cpu: 4, sibling: 5 } : { cpu: Number(cpus.split(",")[0]), sibling: null };
}
export function buildFailure(receipt: Receipt): Cell {
  return absent(
    receipt.timeout || receipt.status === 124
      ? "TIMED_OUT"
      : receipt.signal === "SIGXCPU"
        ? "OVER_BUDGET"
        : "BUILD_FAILED",
    receipt.timeout ? `timed out building: ${receipt.timeout}` : "Comparator build failed",
    receipt,
  );
}
/** `bun build --compile --aot` of one staged entry, from its workspace: the executable, or the cell its failure is. */
async function buildBunAot(workspace: ComparatorWorkspace, bun: string, entry: string, directory: string): Promise<{ binary: string; build: Receipt } | Cell> {
  const binary = join(directory, "bun-aot"),
    build = await buildCommand(bun, ["build", ...workspace.bunBuild, "--compile", "--aot", entry, "--outfile", binary], workspace.directory);
  return build.status === 0 && !build.timeout ? { binary, build } : buildFailure(build);
}
/** ScriptC's native build of one staged entry, Node islands off, from the workspace like every other comparator
 * build (its linker resolves a relative library name against the cwd): the executable, or its refusal or failure. */
async function buildScriptC(root: string, scriptc: NonNullable<Pins["scriptc"]>, entry: string, workspace: ComparatorWorkspace, directory: string): Promise<{ binary: string; build: Receipt } | Cell> {
  // The wrapper and the one project config ScriptC reads beside it, in a
  // directory of their own so Bun's workspace config stays apart.
  const wrapper = workspace.write("scriptc/entry.mjs", "import " + JSON.stringify(entry) + ";\n");
  workspace.write("scriptc/tsconfig.json", scriptcProject(root));
  const binary = join(directory, "scriptc-native");
  rmSync(binary, { force: true });
  const build = await buildCommand(
    process.execPath,
    [scriptc.command, "build", wrapper, "--node-islands=off", "--optimization=release", "--target-cpu=native", "--print=diagnostics", "-o", binary],
    workspace.directory,
    // A staged workspace is built once. Keep its checker inside the build's
    // owned group instead of letting ScriptC start a reusable server.
    COUNTING ? {
      extra: { SCRIPTC_CHECKER_SERVER: "0" },
      budget: { elapsedMs: 600_000, idleMs: COMMAND_IDLE_GUARD_MS },
    } : {},
  );
  if (build.timeout) {
    rmSync(binary, { force: true });
    return buildFailure(build);
  }
  let report: { success?: boolean; diagnostics?: { category: string; code: string; message: string }[] } | null = null;
  try {
    report = JSON.parse(build.stdout);
  } catch {}
  if (build.status === 0 && !build.timeout && report?.success === true && !report.diagnostics?.some((d) => d.code === "SC8001"))
    return { binary, build };
  if (report?.success === false && report.diagnostics?.length && report.diagnostics.every((d) => d.category !== "environment" && d.category !== "internal"))
    return absent("REFUSED", report.diagnostics.map((d) => d.code + ": " + d.message).join("; "), { build: build as unknown as Json, report: report as unknown as Json });
  return buildFailure(build);
}
export async function hostColumns(
  root: string,
  name: string,
  sourceHarness: string,
  input: string[],
  out: string,
  sources: readonly string[],
  settle: CountSettle | undefined,
  scriptcDeclarations?: string,
): Promise<Hosts> {
  // Building and running a case's host columns: inside a reservation (a
  // benchmark session's), that one; alone, what this job held before.
  outsideWorkspace(root, "the repository root");
  outsideWorkspace(out, "the output directory");
  await admitJob({ key: "bench-host-columns", what: `benchmark host columns for ${name}` });
  const pins = pinnedComparators(root),
    directory = join(out, name + ".hosts");
  mkdirSync(directory, { recursive: true });
  const workspace = comparatorWorkspace(root, sources, workspacePath(out, name));
  try {
    return await workspaceColumns(root, name, sourceHarness, input, pins, directory, workspace, settle, scriptcDeclarations);
  } finally {
    workspace.remove();
  }
}
async function workspaceColumns(root: string, name: string, sourceHarness: string, input: string[], pins: Pins,
  directory: string, workspace: ComparatorWorkspace, settle: CountSettle | undefined, scriptcDeclarations?: string): Promise<Hosts> {
  const canonical = join(root, "benchmarks/common/bench.mjs");
  const timer = workspace.write("timer.ts", projectedTimer(readFileSync(canonical, "utf8")));
  let source = readFileSync(sourceHarness, "utf8");
  const imports = [...source.matchAll(/from\s+["']([^"']+)["']/g)];
  for (const match of imports) {
    const target = resolve(dirname(sourceHarness), match[1]);
    source = source.replace(
      match[0],
      "from " + JSON.stringify(target === canonical ? timer : workspace.staged(target)),
    );
  }
  if (name === "elementwise")
    source = source.replace(
      "const xs = new Array(4096).fill(1);",
      "const xs: number[] = new Array<number>(4096).fill(1);",
    );
  assert.ok(source.includes(timer), "host driver does not use the shared timer");
  assert.ok(!source.includes("@scriptc/node"), "explicit ScriptC Node bridges are forbidden");
  const entry = workspace.write("entry.ts", source), cwd = workspace.directory;
  const cells = Object.fromEntries(
    COMPARATORS.map((c) => [
      c,
      absent("NOT_PROVIDED", "Pinned comparator artifact is not installed"),
    ]),
  ) as Hosts["cells"];
  if (process.env.NTS_BENCH_LANES)
    for (const column of ["Bun JIT", "Bun AOT", "ScriptC"] as const)
      cells[column] = absent("NOT_RUN", "Filtered native run requests the node oracle only");
  const cold: Cold = { launcher: buildLauncher(join(directory, "launcher"), affinity(false)), directory: join(directory, "cold"), cwd };
  // Count mode: the oracle first, uncounted, so no count decides the answer.
  const oracle = COUNTING ? await oracleRun(process.execPath, [entry, ...input], cwd) : undefined;
  if (oracle && oracle.status !== "OK") {
    for (const column of COMPARATORS)
      cells[column] = absent("NOT_RUN", "No node oracle: " + (oracle.reason ?? oracle.status));
  } else {
    cells.node = oracle && process.env.NTS_BENCH_LANES
      ? absent("NOT_RUN", "Filtered count: node ran only as the uncounted checksum oracle")
      : await measure(process.execPath, [entry, ...input], cwd, oracle?.checksum ?? null, null, `${name}-node`, cold, "jit", { row: name, column: "node", root }, settle);
    const expected = oracle ? oracle.checksum : cells.node.status === "OK" ? cells.node.checksum : null;
    if (pins.bun && !process.env.NTS_BENCH_LANES) {
      cells["Bun JIT"] = await measure(pins.bun, [...workspace.bunRun, entry, ...input], cwd, expected, null, `${name}-bun-jit`, cold, "jit", { row: name, column: "Bun JIT", root }, settle);
      const aot = await buildBunAot(workspace, pins.bun, entry, directory);
      // `bun build --compile` bundles the program with Bun's runtime, which
      // still runs it through JavaScriptCore's tiers: a JIT column, settled
      // and confirmed as one.
      cells["Bun AOT"] = "status" in aot ? aot : await measure(aot.binary, input, cwd, expected, aot.build, `${name}-bun-aot`, cold, "jit", { row: name, column: "Bun AOT", root }, settle);
    }
    if (pins.scriptc && !process.env.NTS_BENCH_LANES) {
      // Only the counted build has the elapsed guard for this type check.
      // Node and Bun have already run with just the executable manifest.
      if (COUNTING && scriptcDeclarations) workspace.stage(readComparatorSources(scriptcDeclarations));
      const scriptc = await buildScriptC(root, pins.scriptc, entry, workspace, directory);
      cells.ScriptC = "status" in scriptc ? scriptc
        : await measure(scriptc.binary, pins.scriptc.argvPrefix ? [entry, ...input] : input, cwd, expected, scriptc.build, `${name}-scriptc`, cold, "aot", null, undefined);
    }
  }
  const artifacts = [join(directory, "bun-aot"), join(directory, "scriptc-native")]
    .filter(existsSync)
    .map((path) => ({ path, sha256: sha256(path) }));
  return {
    cells,
    ...(oracle ? { oracle } : {}),
    provenance: {
      pins: pins.declaration,
      artifacts,
      workspace: { directory: cwd, files: workspace.manifest() },
      builds: pins.builds as unknown as Json,
      input,
      sourceHarness,
      timerContract: "opaque-bit-input-v1",
    },
  };
}
/** A launch row: every column's cells, the launcher's own floor in the same sitting, and what built them; a peak-RSS row also its sized workload. */
export type LaunchRow = { kind: typeof LAUNCH_KIND | typeof PEAK_RSS_KIND | typeof EXECUTABLE_SIZE_KIND; cells: Record<string, Cell>; floor: Json; provenance: Json; sized?: Sized; oracle?: Cell };
const NTS_TARGETS = [{ column: "nts C", backend: "c" }, { column: "nts LLVM", backend: "llvm" }] as const;

/**
 * The executable `nts build` makes of a launch case for one backend: a
 * generated project whose config declares one `app.cli` product, built by the
 * same `nts` the run measures, so the row times what a user would ship
 * (tooling/bench/README.md, "Launch rows").
 */
async function buildNts(root: string, nts: { binary: string; sha256: string; version: string; sourceDigest: string }, entry: string, directory: string,
  backend: "c" | "llvm", tools?: ReturnType<typeof sizeToolchain>): Promise<{ binary: string; recipe: Json } | Cell> {
  const project = join(directory, `nts-${backend}`);
  rmSync(project, { recursive: true, force: true });
  mkdirSync(project, { recursive: true });
  writeFileSync(join(project, "tsconfig.json"), JSON.stringify({ extends: join(root, "tsconfig.fixtures.json"), files: [entry] }));
  writeFileSync(join(project, "nts.config.ts"), [
    `import { defineConfig, app } from ${JSON.stringify(join(root, "tooling/config/src/index.ts"))};`,
    `export default defineConfig({ tsconfig: "./tsconfig.json", products: { program: app.cli({ entry: ${JSON.stringify(entry)}, backend: ${JSON.stringify(backend)} }) } });`,
    "",
  ].join("\n"));
  const output = join(project, "out"), command = ["build", join(project, "tsconfig.json"), "--out", output];
  const build = await buildCommand(nts.binary, command, project, { extra: { NTS_NODE: process.execPath, ...(tools ? { CC: tools.clang.path } : {}) } });
  const recipe = { tool: "nts build", backend, product: "app.cli", command: [nts.binary, ...command], ntsSha256: nts.sha256, ntsSourceDigest: nts.sourceDigest, ntsVersion: nts.version,
    config: readFileSync(join(project, "nts.config.ts"), "utf8"), ...(tools ? { clang: tools.clang } : {}) };
  if (build.status !== 0 || build.timeout) {
    const refusal = `${build.stderr}\n${build.stdout}`.split("\n").find((line) => /(?:declined:|\bNTS\d{4}\b|\bTS\d{4,}\b)/.test(line));
    return refusal && !build.timeout ? absent("REFUSED", refusal.trim(), { build: build as unknown as Json, recipe }) : { ...buildFailure(build), details: { build: build as unknown as Json, recipe } as Json };
  }
  const built = readdirSync(join(output, "program"), { withFileTypes: true }).filter((entry) => entry.isDirectory())
    .map((entry) => join(output, "program", entry.name, "program")).filter(existsSync);
  if (built.length !== 1) throw new ToolingInstrumentError("tooling-setup", `nts build left ${built.length} executables for ${entry} on ${backend}`);
  return { binary: built[0]!, recipe: { ...recipe, build: build as unknown as Json, artifactSha256: sha256(built[0]!) } };
}

/**
 * The nts that builds launch rows: beside nts-bench, and built from exactly
 * the measured commit's sources under its roots (`nts version`'s source
 * digest, tooling/cli/source_identity.rs).
 */
export function ntsIdentity(binary: string, root: string, commit: string): { binary: string; sha256: string; version: string; sourceDigest: string } {
  if (!existsSync(binary)) throw new ToolingInstrumentError("tooling-setup", `launch rows build with ${binary}, which does not exist; build the workspace with cargo build --release`);
  const version = spawnSync(binary, ["version"], { encoding: "utf8" });
  if (version.status !== 0) throw new ToolingInstrumentError("tooling-setup", `${binary} version failed: ${version.stderr}`);
  const named = /^source digest ([0-9a-f]{64})$/m.exec(version.stdout)?.[1];
  if (!named) throw new ToolingInstrumentError("tooling-setup", `${binary} names no source digest; rebuild it with cargo build --release`);
  requireCoveredDepInfo(binary, "nts", root, commit);
  requireSourceDigest(root, commit, "nts", named, binary);
  return { binary, sha256: sha256(binary), version: version.stdout.trim(), sourceDigest: named };
}

/**
 * A launch case's row: nts C and LLVM as `nts build` makes them, node and
 * Bun JIT on the case itself, Bun AOT and ScriptC built from it, and
 * /bin/true as the launcher's floor, all timed in one rotating sitting by the
 * one launch timer under one environment and cwd. Its marker
 * (launch-marker.ts) says what the row ranks by: a peak-RSS row's cells also
 * carry the peak resident set of the same launches (peak-rss-cell.ts).
 * Columns that cannot run keep their reason; nothing here is a verdict
 * (run-producers.ts and run-record.ts decide those).
 */
export async function launchColumns(root: string, name: string, out: string, ntsBinary: string, commit: string, sources: readonly string[]): Promise<LaunchRow> {
  outsideWorkspace(root, "the repository root");
  outsideWorkspace(out, "the output directory");
  // The session's commit, as begin recorded it; the checkout must still be it, clean.
  const head = spawnSync("git", gitArguments(["rev-parse", "HEAD"]), { cwd: root, encoding: "utf8" }).stdout.trim();
  if (head !== commit) throw new ToolingInstrumentError("tooling-setup", `the checkout moved to ${head.slice(0, 12)} during a session measuring ${commit.slice(0, 12)}`);
  const marker = readLaunchMarker(root, name), size = marker.metric === "executable-size";
  const tools = size ? sizeToolchain() : undefined;
  await admitJob({ key: "bench-host-columns", what: `benchmark launch row for ${name}` });
  const pins = pinnedComparators(root), directory = join(out, name + ".launch");
  rmSync(directory, { recursive: true, force: true });
  mkdirSync(directory, { recursive: true });
  const nts = ntsIdentity(ntsBinary, root, commit);
  const workspace = comparatorWorkspace(root, sources, workspacePath(out, name));
  try {
    return await launchWorkspace(root, name, commit, marker, tools, pins, nts, directory, workspace);
  } finally {
    workspace.remove();
  }
}
/** A launch column: what the sitting launches from the workspace, and what its cell records beside the timing. */
export type LaunchColumnPlan = { column: string; argv: string[]; extra: Record<string, Json> };
/**
 * A launch row's comparator columns for the staged entry: node and Bun run
 * it, and Bun AOT and ScriptC are built from the workspace. Every argv is
 * launched with the workspace as its cwd; a build that fails is its cell.
 */
export async function launchComparators(root: string, pins: Pins, workspace: ComparatorWorkspace, staged: string, directory: string)
  : Promise<{ columns: LaunchColumnPlan[]; cells: Record<string, Cell> }> {
  const columns: LaunchColumnPlan[] = [], cells: Record<string, Cell> = {};
  columns.push({ column: "node", argv: [process.execPath, staged], extra: { flags: [] } });
  if (pins.bun) {
    columns.push({ column: "Bun JIT", argv: [pins.bun, ...workspace.bunRun, staged], extra: { flags: [...workspace.bunRun] } });
    const aot = await buildBunAot(workspace, pins.bun, staged, directory);
    if ("status" in aot) cells["Bun AOT"] = aot;
    else columns.push({ column: "Bun AOT", argv: [aot.binary], extra: { build: aot.build as unknown as Json, artifactSha256: sha256(aot.binary) } });
  }
  if (pins.scriptc) {
    const scriptc = await buildScriptC(root, pins.scriptc, staged, workspace, directory);
    if ("status" in scriptc) cells.ScriptC = scriptc;
    else columns.push({ column: "ScriptC", argv: pins.scriptc.argvPrefix ? [scriptc.binary, staged] : [scriptc.binary],
      extra: { build: scriptc.build as unknown as Json, artifactSha256: sha256(scriptc.binary) } });
  }
  return { columns, cells };
}
async function launchWorkspace(root: string, name: string, commit: string, marker: ReturnType<typeof readLaunchMarker>,
  tools: ReturnType<typeof sizeToolchain> | undefined, pins: Pins, nts: ReturnType<typeof ntsIdentity>, directory: string,
  workspace: ComparatorWorkspace): Promise<LaunchRow> {
  const peak = marker.metric === "peak-rss", size = marker.metric === "executable-size";
  // nts builds the case where it sits, as a user would; the comparators run
  // its staged copy, from the workspace, as every column's cwd.
  const entry = join(root, "benchmarks/cases", name, "case.ts"), staged = workspace.staged(entry), cwd = workspace.directory;
  const cells: Record<string, Cell> = Object.fromEntries(SESSION_COLUMNS.map((column) => [column,
    column === "nts JVM" ? absent("NOT_RUN", peak ? "Peak-RSS rows measure native executables and the engines; the JVM's footprint is not in this group"
      : "Startup rows measure native executables and the engines; the JVM's launch is not in this group")
      : column === "nts f64" ? absent("NOT_RUN", "The unspecialized control prices number specialization in throughput; a launch row has no such build")
      : column === "C++" || column === "Java" ? absent("NOT_PROVIDED", peak ? "A peak-RSS row launches a whole program; the hand-written references are linked to the throughput driver only"
        : "No hand-written reference for a launch case")
        : absent("NOT_PROVIDED", "Pinned comparator artifact is not installed")]));
  const columns: LaunchColumnPlan[] = [];
  for (const { column, backend } of NTS_TARGETS) {
    const built = await buildNts(root, nts, entry, directory, backend, tools);
    if ("status" in built) cells[column] = built;
    else columns.push({ column, argv: [built.binary], extra: { recipe: built.recipe } });
  }
  const comparators = await launchComparators(root, pins, workspace, staged, directory);
  columns.push(...comparators.columns);
  Object.assign(cells, comparators.cells);
  const sizes = new Map<string, SizeObservation>();
  if (tools) for (const { column, argv } of columns) {
    if (column === "node" || column === "Bun JIT") continue;
    const productDirectory = join(directory, column.replaceAll(" ", "-"));
    mkdirSync(productDirectory, { recursive: true });
    sizes.set(column, executableSize(argv[0]!, productDirectory, tools,
      column.startsWith("nts ") ? "nts runtime linked into the product; native dependencies disclosed by ELF and loader closure"
        : column === "Bun AOT" ? "Bun runtime embedded by bun build --compile --aot; dynamic dependencies disclosed separately"
        : "ScriptC runtime linked by its native build; Node islands off; dynamic dependencies disclosed separately"));
  }
  const floor = { column: "floor", argv: ["/bin/true"], extra: {} };
  const launcher = buildLauncher(join(directory, "launcher"), affinity(false));
  const environment = launchEnvironment(join(directory, "environment"));
  const sitting = await launchSitting({ launcher, ...launchCpu(), cwd, environment, warmups: LAUNCH_WARMUPS, launches: LAUNCH_COUNT,
    columns: [...columns, floor].map(({ column, argv }) => ({ label: column, argv })), out: join(directory, "sitting") });
  for (const [index, { column, argv, extra }] of columns.entries()) {
    const observed = sitting.columns[index]!;
    cells[column] = launchCell(observed.details, { ...extra, argv, cwd, stdout: observed.stdout }, observed.stderr);
  }
  const oracle = size ? cells.node! : undefined;
  if (size) {
    // Output verification still uses node. It is an oracle, not a standalone
    // executable-size comparator: the engines ship no product for this source.
    const checksum = oracle?.status === "OK" ? oracle.checksum : null;
    const stripped = sizes.size ? await launchSitting({ launcher, ...launchCpu(), cwd, environment, warmups: 0, launches: 1,
      columns: [...sizes].map(([label, observation]) => ({ label, argv: [observation.stripped.path, ...columns.find(column => column.column === label)!.argv.slice(1)] })), out: join(directory, "stripped-sitting") }) : null;
    for (const [index, [column, observation]] of [...sizes].entries()) {
      verifySizeArtifacts(observation);
      const original = cells[column]!, one = stripped!.columns[index]!.details.launches[0]!;
      if (original.status === "OK" && (one.status !== 0 || one.timedOut || one.stdoutSha256.slice(0, 16) !== original.checksum))
        throw new ToolingInstrumentError("tooling-setup", `${name}/${column}: stripped executable failed or changed output`);
      cells[column] = { ...original, executableSize: original.status === "OK" ? { ...observation, strippedLaunch: one } : null };
    }
    for (const column of Object.keys(cells)) {
      if (column === "node" || column === "Bun JIT") cells[column] = absent("NOT_PROVIDED", "This engine runs source; it produces no standalone executable for this product", cells[column]);
      else if (cells[column]!.status === "OK" && (!checksum || cells[column]!.checksum !== checksum))
        cells[column] = absent("INVALID", "Node oracle did not complete or product output disagrees", cells[column]);
      if (cells[column]!.status !== "OK") cells[column] = { ...cells[column]!, executableSize: null };
    }
  }
  if (peak) for (const column of Object.keys(cells)) cells[column] = peakRssCell(cells[column]!, `${name}/${column}`);
  const measuredFloor = sitting.columns.at(-1)!;
  return {
    kind: size ? EXECUTABLE_SIZE_KIND : peak ? PEAK_RSS_KIND : LAUNCH_KIND,
    ...(oracle ? { oracle } : {}),
    ...(marker.metric === "peak-rss" ? { sized: { case: marker.case, function: marker.function, input: marker.input } } : {}),
    cells,
    floor: { argv: floor.argv, ...launchSummary(measuredFloor.details.launches.map((launch) => launch.wallNanoseconds)),
      launch: measuredFloor.details as unknown as Json },
    provenance: { protocol: sitting.protocol, cwd, workspace: workspace.manifest(), environment: sitting.environment, environmentSha256: sitting.environmentSha256,
      launcherSha256: sitting.launcherSha256, cpu: sitting.cpu, sibling: sitting.sibling, pins: pins.declaration, builds: pins.builds as unknown as Json, nts: { sha256: nts.sha256, version: nts.version, sourceDigest: nts.sourceDigest }, commit },
  };
}
runAsCommand(import.meta.url,async()=>{
  if (process.argv[2] === "--launch") {
    const [root, name, out, nts, commit, sources] = process.argv.slice(3);
    assert.ok(root && name && out && nts && commit && sources, "host-columns.ts --launch <root> <case> <output> <nts> <session commit> <sources>");
    try { console.log(JSON.stringify(await launchColumns(root, name, out, nts, commit, readComparatorSources(sources)))); }
    catch(error) {
      if(!(error instanceof ToolingInstrumentError))throw error;
      console.error(error.message);process.exitCode=2;
    }
    return;
  }
  const [root, name, harness, out, sources, ...args] = process.argv.slice(2);
  assert.ok(
    root && name && harness && out && sources,
    "host-columns.ts <root> <case> <harness> <output> <sources> [--scriptc-declarations <manifest>] [input]",
  );
  const hasDeclarations = args[0] === "--scriptc-declarations";
  const declarations = hasDeclarations ? args[1] : undefined;
  if (hasDeclarations) assert.ok(declarations, "--scriptc-declarations needs a manifest path");
  const input = hasDeclarations ? args.slice(2) : args;
  try { console.log(JSON.stringify(await hostColumns(root, name, harness, input, out, readComparatorSources(sources), countSettle(hostObservations()), declarations))); }
  catch(error) {
    if(!(error instanceof ToolingInstrumentError))throw error;
    console.error(error.message);process.exitCode=2;
  }
});
