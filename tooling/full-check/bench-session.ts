import { registerCommandCloser, runAsCommand } from "../differential/command-entry/main.ts";
// The session owns one admission and one measurement unit. The supervisor
// recovers the durable prefix after that unit and its workers have stopped.
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { randomUUID } from "node:crypto";
import { existsSync, lstatSync, readFileSync, readdirSync, rmSync, watch, writeFileSync } from "node:fs";
import { constants } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { readJournal } from "../bench/run-journal.ts";
import { parseRun, type Cell } from "../bench/run-record.ts";
import { fromNts, type Metadata } from "../bench/run-producers.ts";
import { cgroupEvents } from "../gate/admit.ts";
import { durableBytes, durableRecord } from "../gate/durable-record.ts";
import { hostObservations, HOST_OBSERVATIONS } from "../gate/host-observations.ts";
import { admitJob } from "../gate/job-admission.ts";
import { JOB_ENV, LINE_ENV } from "../gate/live-admission.ts";
import { measurementAdmission, MeasurementBusy } from "../gate/measurement-admission.ts";
import { toolingSlice, toolingSliceArgs } from "../gate/tooling-slice.ts";
import { oomRank, RANK_SLICES, withOomScore } from "../gate/ranks.ts";
import { temporaryScopeBinding } from "../gate/run-temporary-receipt.ts";
import { userManager, userManagerFailure } from "../gate/user-manager.ts";
import { systemdUnits } from "./background.ts";
import type { BenchAttempt } from "./bench.ts";
import { lowPriority } from "./unit.ts";
import { systemdEnvironment } from "../gate/environment.ts";
import { gateEnvironment, sealOracleRun } from "../gate/canonical-environment.ts";
import { finishRunTemporary } from "../gate/run-temporary.ts";

// The time a session may measure. It starts once the measurement holds the
// reserved core and its memory; waiting for them spends none of it.
export const BENCH_SESSION_BUDGET_MS = 7.5 * 60 * 60_000;
export const BENCH_SESSION_STOP_MS = 5_000;
export const SESSION_OUTCOME = "session.outcome.json";
export const SESSION_JOURNAL = "bench-session.jsonl";
export const SESSION_UNIT = "session.unit.json";
export const BENCH_BUDGET_NO_JOURNAL = "session time budget exhausted before the measurement opened its journal";
export type SessionBudgetObservation={schedule:(expire:()=>void,milliseconds:number)=>()=>void};

type Measurement = { cwd: string; env: NodeJS.ProcessEnv; binary: string; journal: string; run: string };
type MeasurementExit = { status: number; oom: boolean };
type SessionEnd = { status: number | null; oom?: boolean; budgetMs?: number };
/** `budgetUntil` is absent while the measurement still waits for the reserved core and memory. */
type MeasurementUnit = { unit: string; budgetUntil?: number; budgetMs: number; budgetExpired?: true };
const unitPattern = /^nts-bench-session-[\da-f]{8}-(?:[\da-f]{4}-){3}[\da-f]{12}$/;
const legacyJournalPattern = /^bench-[\da-f]{8}-(?:[\da-f]{4}-){3}[\da-f]{12}\.jsonl$/;
const handoffSuffix = ".command.json";

export function readMeasurementUnit(run: string): MeasurementUnit | undefined {
  const receipt = join(run, SESSION_UNIT);
  if (!existsSync(receipt)) return;
  const value = JSON.parse(readFileSync(receipt, "utf8")) as MeasurementUnit;
  assert.ok(typeof value.unit === "string" && unitPattern.test(value.unit) &&
    (value.budgetUntil === undefined || Number.isFinite(value.budgetUntil)) && Number.isFinite(value.budgetMs) && value.budgetMs > 0 &&
    (value.budgetExpired === undefined || value.budgetExpired === true),
    `invalid benchmark measurement unit receipt at ${receipt}`);
  return value;
}

// Remove the legacy readers once verified contains this change and no active run uses the old layout.
export function legacyMeasurementUnits(run: string): string[] {
  if (!existsSync(run)) return [];
  return readdirSync(run, { withFileTypes: true }).filter(entry => entry.isFile() && entry.name.endsWith(handoffSuffix))
    .map(entry => entry.name.slice(0, -handoffSuffix.length)).filter(unit => unitPattern.test(unit));
}

/** Recover the journal only once the units have drained. A retained old handoff names its own journal. */
export function recoveryJournal(run: string): string {
  const journal = join(run, SESSION_JOURNAL);
  if (existsSync(journal) || readMeasurementUnit(run) || !existsSync(run)) return journal;
  const named = legacyMeasurementUnits(run).map(unit => {
    const handoff = join(run, unit + handoffSuffix);
    const command: unknown = JSON.parse(readFileSync(handoff, "utf8")).command;
    assert.ok(Array.isArray(command), `invalid legacy benchmark command in ${handoff}`);
    const flag = command.indexOf("--journal"), path: unknown = command[flag + 1];
    assert.ok(flag >= 0 && command.lastIndexOf("--journal") === flag && typeof path === "string" &&
      legacyJournalPattern.test(basename(path)) && path === join(resolve(run), basename(path)),
      `invalid legacy benchmark journal in ${handoff}: ${String(path)}`);
    return path;
  }).filter(path => existsSync(path));
  const candidates = named.length ? named : readdirSync(run).filter(name => legacyJournalPattern.test(name)).map(name => join(run, name));
  const names = [...new Set(candidates)];
  assert.ok(names.length <= 1, `ambiguous legacy benchmark journals: ${names.sort().join(", ")}`);
  if (names[0] && existsSync(names[0])) assert.ok(lstatSync(names[0]).isFile(), `invalid legacy benchmark journal ${names[0]}`);
  return names[0] ?? journal;
}

/** Either budget owner can record the same decision before requesting the stop. */
export function expireMeasurementBudget(run: string, measurement: MeasurementUnit): void {
  durableRecord(join(run, SESSION_UNIT), { ...measurement, budgetExpired: true } satisfies MeasurementUnit);
}

export function stopBenchmarkMeasurement(unit: string): void {
  assert.match(unit, unitPattern);
  const result = userManager("systemctl", ["--no-block", "stop", `${unit}.service`], { phase: "tooling-cleanup", timeoutMs: 5_000 });
  if (result.status !== 0) throw new Error(`cannot stop ${unit}: ${userManagerFailure(result)}`);
}

/** A launch client's departure does not certify the service's departure. */
export function assertMeasurementDrained(run: string): void {
  const measurement = readMeasurementUnit(run);
  const manager = systemdUnits(lowPriority);
  for (const unit of measurement ? [measurement.unit] : legacyMeasurementUnits(run)) {
    if (manager.running(unit)) throw new Error(`benchmark measurement ${unit} has not drained`);
  }
}
export function observedStatus(code: number | null, signal: NodeJS.Signals | null): number {
  if (code !== null) return code;
  assert.ok(signal, "benchmark child ended without an observable exit");
  return 128 + constants.signals[signal];
}
function exitText(status: number | null): string {
  if (status === null) return "unknown exit status";
  const signal = Object.entries(constants.signals).find(([, number]) => 128 + number === status)?.[0];
  return signal ? `${signal} (exit ${status})` : `exit ${status}`;
}
function endText({ status, oom, budgetMs }: SessionEnd): string {
  if (budgetMs !== undefined) return `session time budget exhausted (${exitText(status)})`;
  return oom ? `OOM kill, ${exitText(status)}` : exitText(status);
}
const exitReceipt = (journal: string) => `${journal}.exit.json`;

export function readMeasurementExit(journal: string): MeasurementExit | undefined {
  const receipt = exitReceipt(journal);
  if (!existsSync(receipt)) return;
  try {
    const value = JSON.parse(readFileSync(receipt, "utf8")) as MeasurementExit;
    assert.ok(Number.isInteger(value.status) && typeof value.oom === "boolean", "invalid benchmark exit receipt");
    return value;
  } catch (error) { console.error(`benchmark exit receipt ${receipt} could not be read:`, error); }
}

async function measure(binary: string, { cwd, env, journal, run }: Measurement): Promise<number> {
  const privateLock = env.NTS_MEASUREMENT_LOCK;
  const fixture = env[HOST_OBSERVATIONS] !== undefined || env.NTS_TEST_ENVIRONMENT !== undefined;
  assert.ok(!fixture || privateLock, "benchmark fixture requires an owned NTS_MEASUREMENT_LOCK");
  assert.ok(!env[JOB_ENV], "a nightly benchmark owns its admission");
  // measurementAdmission reads the process's line. The payload gets the
  // sealed environment, with no inherited unit metadata.
  if (env[LINE_ENV] === undefined) delete process.env[LINE_ENV];
  else process.env[LINE_ENV] = env[LINE_ENV];
  const mutex = measurementAdmission({ lock: privateLock ?? "/tmp/nts-gate/gate.lock.d", priority: "full-check",
    wait: true, quiet: !fixture, report: console.error });
  const abort = new AbortController();
  const unregister = registerCommandCloser("benchmark admission", {
    cancel: () => abort.abort(),
    close: () => { mutex.close(); },
  });
  try {
    const job = await admitJob({ key: "bench-session", what: `measurement bench-session: ${binary} --root ${cwd} --journal ${journal}` },
      { env, signal: abort.signal, joint: mutex, report: console.error });
    try {
      abort.signal.throwIfAborted();
      const host = hostObservations(env), group = host.ownCgroup();
      const before = cgroupEvents(host, group).oom_kill;
      // The core and the memory are held: the supervisor's budget runs from this receipt.
      const waited = readMeasurementUnit(run)!;
      durableRecord(join(run, SESSION_UNIT), { ...waited, budgetUntil: host.wallNow() + waited.budgetMs } satisfies MeasurementUnit);
      const child = spawn(binary, ["--root", cwd, "--journal", journal],
        { cwd, env: { ...env, NTS_BENCH_CPUS: "4" }, stdio: "inherit" });
      const ended = new Promise<{ code: number | null; signal: NodeJS.Signals | null }>((resolve, reject) => {
        child.once("error", reject);
        child.once("close", (code, signal) => resolve({ code, signal }));
      }).then(({ code, signal }) => {
        const status = observedStatus(code, signal);
        let oom = false;
        try { oom = cgroupEvents(host, group).oom_kill > before; }
        catch (error) { console.error("benchmark OOM observation could not be read:", error); }
        durableRecord(exitReceipt(journal), { status, oom } satisfies MeasurementExit);
        return status;
      });
      // systemd signals the whole unit. Wait for the payload before releasing
      // its memory registration or CPU mutex, even during command shutdown.
      const drain = registerCommandCloser("benchmark payload", { close: async () => { await ended; } });
      try { return await ended; }
      finally { drain(); }
    } finally {
      try { job.release(); }
      finally { await job.closed; }
    }
  } catch (error) {
    if (error instanceof MeasurementBusy) {
      console.error(error.message);
      return error.status;
    }
    if (abort.signal.aborted) return 143;
    throw error;
  } finally {
    mutex.close();
    unregister();
  }
}

/** Reuse an already sealed record, including one made before publication was
 * interrupted. Otherwise seal only the producer's newline-committed frames. */
export function recoverSession(tree: string, journal: string, termination: SessionEnd): { record?: string; unreached: string[] } {
  const { raw, unreached } = readJournal(journal);
  const metadata = raw.metadata as Metadata;
  assert.match(metadata.id, /^[a-z0-9-]+$/, "benchmark journal has an invalid record id");
  const record = join(dirname(journal), metadata.id + ".json");
  const retained = join(tree, "results/benchmarks/runs", metadata.id + ".json");
  for (const candidate of [record, retained]) {
    if (!existsSync(candidate)) continue;
    let bytes: Buffer;
    try {
      bytes = readFileSync(candidate);
      const sealed = parseRun(JSON.parse(bytes.toString("utf8")));
      assert.equal(sealed.id, metadata.id, "benchmark record identity disagrees with the journal");
      assert.equal(sealed.sourceCommit, metadata.sourceCommit, "benchmark record source disagrees with the journal");
      const provenance = sealed.provenance;
      const session = provenance && typeof provenance === "object" && !Array.isArray(provenance) ? provenance.session : null;
      // The supervisor may have retained a bare signal before it learned why the controller stopped the unit.
      if (termination.budgetMs !== undefined && !sealed.complete && session && typeof session === "object" && !Array.isArray(session) &&
          session.kind === "recovered" && session.budgetMs === undefined) continue;
    } catch (error) {
      console.error(`benchmark record ${candidate} could not be decoded:`, error);
      continue;
    }
    if (candidate !== record) durableBytes(record, bytes);
    return { record, unreached };
  }
  // A budget ends the night, so a header-only journal is an admitted prefix of
  // length zero, sealed as every case NOT_RUN. Any other interruption with no
  // completed row keeps no record, so the stopped run is started once more.
  if (unreached.length === raw.cases.length && termination.budgetMs === undefined) return { unreached };

  const hosts = Object.fromEntries((raw.measured as { shown: string; hosts?: { cells: Record<string, Cell> } }[])
    .map(row => [row.shown, row.hosts?.cells ?? {}]));
  const prior = metadata.provenance;
  const provenance = prior && typeof prior === "object" && !Array.isArray(prior) ? prior : {};
  const end = endText(termination);
  const session = { kind: "recovered", ...termination, end, unreached };
  durableRecord(record, fromNts({
    ...metadata, complete: false, finishedAt: new Date().toISOString(),
    provenance: { ...provenance, session },
  }, { ...raw, session }, {}, hosts));
  console.error(`benchmarks: ${end}; retained ${raw.cases.length - unreached.length} of ${raw.cases.length} workloads`);
  return { record, unreached };
}

export async function runSession(tree: string, run: string, binary: string, history: string,
  ownerUnit: string, budgetMs = BENCH_SESSION_BUDGET_MS, journal = join(run, SESSION_JOURNAL), observation?:SessionBudgetObservation): Promise<BenchAttempt> {
  assert.match(ownerUnit, /^[a-zA-Z0-9_-]+$/);
  assert.ok(Number.isFinite(budgetMs) && budgetMs > 0, "session budget must be positive");
  assert.ok(!existsSync(journal), "an existing benchmark journal must be recovered before starting a session");
  const budget=observation===undefined?{schedule:(expire:()=>void,milliseconds:number)=>{const timer=setTimeout(expire,milliseconds);return()=>clearTimeout(timer);}}:observation;
  if(!budget||typeof budget.schedule!=='function')throw Error('session budget observation is incomplete');
  assert.equal(spawnSync("systemctl", ["--user", "is-active", "--quiet", ownerUnit]).status, 0,
    "the benchmark session must belong to a running unit");
  assertMeasurementDrained(run);
  const unit = `nts-bench-session-${randomUUID()}`;
  // The unit gets fresh systemd metadata. Its command gets a canonical handoff,
  // including owned temporary storage and any test-owned memory observations.
  const planned = gateEnvironment(process.env, { run: join(run, unit), standalone: !process.env.NTS_GATE_ENV_CONTEXT,
    owned: { NTS_MEMORY_PRIORITY: "full-check", NTS_GATE_COSTS_DIR: history } });
  const sealed = await sealOracleRun(planned);
  const handoff = join(run, `${unit}.command.json`);
  rmSync(exitReceipt(journal), { force: true });
  durableRecord(join(run, SESSION_UNIT), { unit, budgetMs } satisfies MeasurementUnit);
  writeFileSync(handoff, JSON.stringify({ cwd: tree, env: sealed.env, binary, journal, run } satisfies Measurement));
  const binding=temporaryScopeBinding(unit+'.service',ownerUnit+'.service',{slice:toolingSlice()??RANK_SLICES["full-check"],env:sealed.env});
  const child = spawn("systemd-run", ["--user", ...toolingSliceArgs(process.env, "full-check"), `--unit=${unit}`, "--collect", "--quiet", "--wait", "--pipe",
    ...withOomScore(lowPriority(), oomRank("full-check")).map(setting => `--property=${setting}`),
    `--property=TimeoutStopSec=${BENCH_SESSION_STOP_MS / 1000}s`, "--property=KillMode=control-group",
    "--property=OOMPolicy=stop",
    ...binding,
    `--working-directory=${tree}`, ...systemdEnvironment(), "--setenv=NTS_MEMORY_PRIORITY=full-check", `--setenv=NTS_GATE_COSTS_DIR=${history}`,
    process.execPath, fileURLToPath(import.meta.url), "--measure", handoff], { stdio: "inherit" });
  const stop = () => {
    const stopped = spawnSync("systemctl", ["--user", "stop", unit], { encoding: "utf8" });
    if (stopped.status !== 0 && !stopped.stderr.includes("not loaded")) throw new Error(`cannot stop ${unit}: ${stopped.stderr}`);
  };
  let cancelBudget: (() => void) | undefined;
  const startBudget = () => {
    const held = readMeasurementUnit(run);
    if (cancelBudget || held?.budgetUntil === undefined) return;
    cancelBudget = budget.schedule(() => {
      try { expireMeasurementBudget(run, held); stop(); }
      catch (error) { console.error("benchmark budget could not stop its unit; waiting for its outcome:", error); }
    }, budgetMs);
  };
  // The measurement's receipt says when it holds the reserved core (measure).
  const receipt = watch(run, (_event, name) => { if (name === null || name === SESSION_UNIT) startBudget(); });
  receipt.on("error", error => { console.error("benchmark budget could not watch its receipt:", error); });
  startBudget();
  let wrapperStatus: number;
  try {
    const exit = await new Promise<{ code: number | null; signal: NodeJS.Signals | null }>((resolve, reject) => {
      child.once("error", reject);
      child.once("close", (code, signal) => resolve({ code, signal }));
    });
    wrapperStatus = observedStatus(exit.code, exit.signal);
  } finally {
    receipt.close();
    cancelBudget?.();
    assertMeasurementDrained(run);
    rmSync(handoff, { force: true });
    finishRunTemporary(planned.temporary, planned.env.HOME!, true,{host:planned.observations});
  }
  const exhausted = readMeasurementUnit(run)?.budgetExpired === true;
  if (exhausted && !existsSync(journal)) {
    console.error(`not admitted: ${BENCH_BUDGET_NO_JOURNAL}`);
    return { admitted: false, reason: BENCH_BUDGET_NO_JOURNAL, budget: { milliseconds: budgetMs, unreached: [] } };
  }
  if (!exhausted && wrapperStatus === 75 && !existsSync(journal)) return { admitted: false, reason: "not admitted" };
  const measured = readMeasurementExit(journal);
  const status = measured?.status ?? null;
  const oom = measured?.oom ? { oom: true } : {};
  const interrupted = wrapperStatus !== 0 || status !== 0 || exhausted || measured?.oom === true;
  if (exhausted) wrapperStatus = 124;
  if (interrupted && existsSync(journal)) {
    try {
      const { record, unreached } = recoverSession(tree, journal, { status, ...oom, ...(exhausted ? { budgetMs } : {}) });
      return { admitted: true, status, wrapperStatus, ...oom, ...(record ? { record } : {}),
        ...(exhausted ? { budget: { milliseconds: budgetMs, unreached } } : {}) };
    }
    catch (error) { console.error("benchmark prefix could not be retained:", error); }
  }
  return { admitted: true, status, wrapperStatus, ...oom };
}

runAsCommand(import.meta.url,async()=>{
  if (process.argv[2] === "--measure") {
    const request = JSON.parse(readFileSync(process.argv[3]!, "utf8")) as Measurement;
    return measure(request.binary, request);
  } else {
    const [tree, run, binary, history, ownerUnit, budget] = process.argv.slice(2);
    try {
      const outcome = await runSession(tree, run, binary, history, ownerUnit, budget === undefined ? undefined : Number(budget));
      durableRecord(join(run, SESSION_OUTCOME), outcome);
      if (outcome.admitted) {
        assert.ok(outcome.wrapperStatus !== undefined, "benchmark session has no supervisor exit");
        process.exitCode = outcome.wrapperStatus;
      } else process.exitCode = 75;
    } catch (error) { console.error(error); process.exitCode = 1; }
  }
});
