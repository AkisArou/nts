// A measurement: gate steps at one commit, run the way the full run runs them
// in the full check's own tree and target, in the gate's canonical environment.
// The controller's runner handles count seeds and culprit count comparisons.
// Other steps use pinned.sh and the candidate's runner.
import { isDeepStrictEqual, stripVTControlCharacters } from "node:util";
import { randomUUID } from "node:crypto";
import { spawnSync } from "node:child_process";
import { closeSync, existsSync, mkdirSync, openSync, readFileSync, rmSync, statSync, symlinkSync, writeFileSync } from "node:fs";
import { basename, dirname, join, relative, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { NATIVE_COUNT_PROTOCOL, PLATFORM_PROGRAMS, PLATFORMS_UNRUN_OK, unrunPlatforms, type UnrunPolicy } from "../gate/verdict-policy.ts";
import { textOnlyDiskFull } from "../differential/command-entry/instrument.ts";
import { measurementRunName, type Layout, type RunRecord } from "./state.ts";
import {readStepBaseline} from "../gate/step-time.ts";
import { newToolingSlice, toolingSlice } from "../gate/tooling-slice.ts";
import { MEASUREMENT_HOLD, MEASUREMENT_INTERRUPTION, MEASUREMENT_INTERRUPTED_STATUS, readMeasurementProgress, runKey, runLedger, type RunBounds } from "./measure-command.ts";
import { HOST_OBSERVATION_ENVIRONMENT, hostObservations, type HostObservations } from "../gate/host-observations.ts";
import { historyFile } from "../gate/step-scheduling.ts";
import {nodePin} from "../bootstrap/node.ts";
import {hostTool, nodeToolchain} from "../gate/toolchain.ts";
import {candidateCommand} from '../landing/candidate-environment.ts';
import {gateInterruption, launcherEnvironment} from '../landing/run.ts';
import {GateResource} from '../gate/gate-resource.ts';
import {retainTarget} from '../gate/incremental-retention.ts';
import {fullOwned} from '../census/full-plan.ts';
import {CENSUS_HELD_STATUS,CENSUS_INCOMPLETE_STATUS} from '../census/recorded-run.ts';
import {refusalCeilingIdentity} from "../census/profile-refusal-pairs.ts";
import { validContract, type VerdictContract } from "../gate/verdict-contract.ts";
import { LANDING_HOME } from "../landing/queue.ts";
import { committedInventory, hasInventoryWriters, INVENTORY_PATHS, treeOf } from "../landing/git.ts";
import { FULL_GATE_RECORD, fullGateRetirements, parseFullGateRecord, restoreFullGateAllowances } from "../gate/full-gate-census.ts";
import { checkedInventoryOutput, INVENTORY_POLICY, INVENTORY_POLICY_STEPS, type InventoryPolicy } from "../gate/landing-inventory-output.ts";
import { ACCEPTED_BASE } from "../gate/accepted-revision-data.ts";
import { inventoryPolicyPath } from "../landing/inventories.ts";
import type { VerdictStore } from "../landing/verdict.ts";
import { measureWithLanding } from "./landing-verdict.ts";
import {withCargoConfigurationSync} from '../gate/cargo.ts';
import { PRIORITIES, RANK_SLICES, rankOfSlice, type Priority } from "../gate/ranks.ts";
import { versionedRecord } from "../gate/state-file.ts";
import { assertStateVersion } from "../gate/state-version.ts";
import { framedFailureEvidence } from "../gate/failure-identity.ts";
import { isCommandExit, runAsCommand } from "../differential/command-entry/main.ts";
import { newJob, readOutcome, writeOutcome, type Job, type Outcome, type Units, type UnitSpec } from "./background.ts";
import { Git, type RevertRange } from "./git.ts";
import { layout as defaultLayout } from "./layout.ts";
import { NATIVE_COUNTS } from "./counts.ts";
import { BLOCKERS_RAW_LOG, blockerFailures } from "../conformance/blocker-evidence.ts";
import { probeInstruments, type Probe } from "./culprit.ts";

const COUNT_PROBE_ENTRY = relative(fileURLToPath(new URL("../..", import.meta.url)),
  fileURLToPath(new URL("../bench/native-counts.ts", import.meta.url)));
export const MIXED_PROBE_CANDIDATE = "candidate";
const MIXED_PROBE_COMBINED = "combined";

/**
 * The ledger a measured candidate's own code reserves in, an owned value
 * (which no candidate's canonical environment counts as an experiment): one
 * a test supplies, else the run folder's own (measure-command.ts's
 * `runLedger`), which no other job writes.
 */
export const candidateLedger = (owned: Readonly<Record<string, string>> | undefined, run: string) => owned?.NTS_MEMORY_LEDGER ?? runLedger(run);

/** Where a measured run's own disk capability sits (`candidateDiskCapacity`). */
export const runDiskCapacity = (run: string) => join(run, "disk-capacity.json");

/**
 * The disk capability a measured candidate's own code admits by, an owned
 * value like its ledger: one a test supplies, else the run folder's own,
 * which names no pool. The pool and its trees are the machine's, kept by
 * main's upkeep, never a probe's. A candidate whose code predates admission
 * by free space (d895f9be0a62) otherwise charges a cold-build promise for
 * every attached pool tree it reads, live workers' included: on 2026-11-28
 * that held culprit probes at 0cd07c4baf18, 158ea41a14c7 and 213b5c638852
 * with 50-60 GiB free above a 40 GiB floor (#1156). Without a pool it admits
 * by free space and its floor alone, as today's code does with one.
 */
export function candidateDiskCapacity(owned: Readonly<Record<string, string>> | undefined, run: string): string {
  if (owned?.NTS_DISK_CAPACITY) return owned.NTS_DISK_CAPACITY;
  const path = runDiskCapacity(run);
  writeFileSync(path, JSON.stringify({ version: 1, pool: null }) + "\n");
  return path;
}

/**
 * A step's result as the full check reads it: a skip the policy accepts is a
 * pass, and a platform's programs left unrun hold a step that passed, unless
 * the policy lets that platform stay unrun (verdict-policy.ts).
 */
export type StepResult = "PASS" | "FAIL" | "HELD";

type StepVerdict = "green" | "red" | "held";
type MeasuredVerdict = { verdict: StepVerdict; reason?: string };

export type Measurement = {
  commit: string;
  run: string;
  steps: Record<string, StepResult>;
  reasons: Record<string, string>;
  reused?: string[];
  /** Complete canonical failure details, absent when unavailable. */
  failures?: Record<string, string[]>;
} & (MeasuredVerdict | { verdict: "interrupted"; reason: string });

export function verdictOf(steps: Record<string, StepResult>): StepVerdict {
  const values = Object.values(steps);
  return values.includes("FAIL") ? "red" : values.every(v => v === "PASS") ? "green" : "held";
}

/** A run-level hold leaves each measured step's verdict intact. */
function measuredVerdict(steps: Record<string, StepResult>, reason?: string): MeasuredVerdict {
  return reason ? { verdict: "held", reason } : { verdict: verdictOf(steps) };
}

type Summary = {
  verdict?: string;
  interrupted?: unknown;
  fail_fast?: boolean;
  fail_fast_step?: unknown;
  report_failure?: unknown;
  wall_s?: number;
  identities?: { commit?: string };
  environment?: { canonical?: boolean };
  executed?: string[];
  steps?: { name: string; verdict: string; reason?: string; accepted?: boolean; instrument?: unknown; origin?: unknown }[];
};

const PLATFORM_STEPS = new Set(Object.values(PLATFORM_PROGRAMS).map(programs => programs.step));
type RunText = (path: string) => string | null;
const runText: RunText = path => existsSync(path) ? readFileSync(path, "utf8") : null;
const logOf = (run: string, step: string, read: RunText) => { try { return read(join(run, `${step}.log`)) ?? ""; } catch { return ""; } };

export function readBlockerFailures(run: string | undefined): ReturnType<typeof blockerFailures> {
  if (!run) return undefined;
  try {
    const log = runText(join(run, BLOCKERS_RAW_LOG)) ?? (basename(run) === MIXED_PROBE_COMBINED
      ? runText(join(dirname(run), MIXED_PROBE_CANDIDATE, BLOCKERS_RAW_LOG)) : null);
    return log === null ? undefined : blockerFailures(log);
  } catch { return undefined; }
}

export function withBlockerSubjects(probe: Probe, run = probe.run): Probe {
  if (probe.verdict !== "red" && probe.verdict !== "green") return probe;
  if (probe.failures?.blockers !== undefined && probe.unmeasuredSubjects?.blockers !== undefined) return probe;
  const blockers = readBlockerFailures(run);
  if (!blockers) return { ...probe, unmeasured: [...new Set([...probe.unmeasured ?? [], "blockers"])] };
  return { ...probe, failures: { ...probe.failures, blockers: blockers.failed },
    unmeasuredSubjects: { ...probe.unmeasuredSubjects, blockers: blockers.unmeasured } };
}

/** Both census reports use the stable timeout reason for culprit identity. */
function censusTimeoutIdentity(kind:string,path:string,reason:string):string|undefined {
  const match=/^timeout \((emit|host link|execution) exceeded ([1-9][0-9]*) CPU seconds\)$/.exec(reason);
  if(!match)return undefined;
  const seconds=Number(match[2]);
  return Number.isSafeInteger(seconds)?JSON.stringify([kind,path,match[1],seconds]):undefined;
}

/** Complete census verdict detail only; an exit status or truncated list proves no identity. */
export function censusFailureIdentity(text: string): string[] | undefined {
  const lines = stripVTControlCharacters(text).split(/\r?\n/);
  const failures: string[] = [];
  let active = false, pendingSection = false, kind = "", expected = 0, rows: string[] = [];
  let categories = new Set<string>();
  const finish = () => {
    if (["REGRESSED", "CHANGED", "MISSING"].includes(kind)) {
      if (rows.length !== expected || rows.some(row => row.startsWith("... "))) return false;
      for(const row of rows){
        const timeout=kind==="REGRESSED"?/^(.+): (?:pass|fail) -> no-verdict \((timeout .+)\)$/.exec(row):null;
        if(timeout){
          const identity=censusTimeoutIdentity(kind,timeout[1]!,timeout[2]!);
          if(!identity)return false;
          failures.push(identity);
        }else failures.push(JSON.stringify([kind,row]));
      }
    }
    return true;
  };
  for (const line of lines) {
    const completed=/^  COMPLETED FAILURE: ([a-z-]+) ("(?:[^"\\]|\\.)*"): (.*)$/.exec(line);
    if(completed){
      const [,type,encoded,reason]=completed;
      try{
        const subject=JSON.parse(encoded!) as string;
        // The old TypeScript receipt put the suite in its subject and the
        // actual path in its diagnostic. It cannot certify a stable identity.
        if(type==="typescript-unmeasured"&&!/\.(?:tsx?|mts|cts)$/.test(subject))return;
        const prefix="unmeasured case: ";
        if(type==="typescript-unmeasured"&&reason!.startsWith(prefix+"timeout (")){
          const identity=censusTimeoutIdentity(type,subject,reason!.slice(prefix.length));
          if(!identity)return;
          failures.push(identity);
        }else failures.push(JSON.stringify([type,subject]));
      }catch{return;}
    }
    if (/^  against .+:$/.test(line)) {
      if (!finish() || pendingSection) return;
      pendingSection = true; categories = new Set();
      active = true; kind = ""; rows = []; expected = 0;
    } else if (active) {
      const header = /^    +([0-9]+)  ([A-Z][A-Z ,]*|pending)$/.exec(line);
      if (header) {
        if (!finish()) return;
        expected = Number(header[1]); kind = header[2]!; rows = [];
        if (!Number.isSafeInteger(expected) || categories.has(kind)) return;
        categories.add(kind);
      } else if (/^              \S/.test(line)) rows.push(line.slice(14));
      else if (line.trim()) {
        if (!finish()) return;
        active = false; kind = ""; rows = [];
      }
    }
    if (pendingSection && (/^  NOT RECONCILED:/.test(line) || line === "  reconciled" || line === CENSUS_HELD_STATUS || line === CENSUS_INCOMPLETE_STATUS)) {
      if (!categories.has("REGRESSED") || !categories.has("CHANGED")) return;
      pendingSection = false;
    }
    if (line.includes("NOT RECONCILED:") && line.trim() !== "NOT RECONCILED: the recorded outcomes changed; see above, then re-record with --record if intended") return;
  }
  if (!finish() || pendingSection || !failures.length) return;
  return [...new Set(failures)].sort();
}

/** Where the tooling step's runner writes its whole output in a run (all.sh `tooling_tests`). */
export const TOOLING_RAW_LOG = "tooling-tests.raw.log";

/** Failed and unfinished files from a complete toolingTimesReport. A termination
 * with no retained failures and a matching pressure observation was held. */
export function toolingFailureIdentity(text: string): string[] | undefined {
  let total = 0, rows = 0;
  const failed = new Set<string>(), terminated = new Set<string>(), pressure = new Set<string>();
  for (const line of stripVTControlCharacters(text).split(/\r?\n/)) {
    const head = /^tooling files: ([0-9]+) in /.exec(line);
    if (head) total += Number(head[1]);
    const row = /^tooling file ( *[0-9.]+ s from +[0-9.]+ s| unfinished)  (\S+)( \(failed\))?$/.exec(line);
    if (row) rows++;
    if (row && (row[1] === " unfinished" || row[3])) failed.add(row[2]!);
    const ended = /^tooling file FAIL: (\S+); process terminated mid-file \(status 2\); \d+ completed assertion\(s\), 0 failure\(s\) retained$/.exec(line);
    if (ended) terminated.add(ended[1]!);
    const held = /^PressureError: resident case (\S+) completed beside (?:aggregate|system)-pressure; its enclosing memory observation holds the run$/.exec(line);
    if (held) pressure.add(held[1]!);
  }
  if (rows !== total) return;
  const held = [...terminated].filter(path => pressure.has(path));
  const files = [...failed].filter(file => !held.some(path => path === file || path.endsWith(`/${file}`)));
  return files.length ? files.sort() : undefined;
}

function profileFailureIdentity(text: string): string[] | undefined {
  const lines = stripVTControlCharacters(text).split(/\r?\n/);
  const refusal = lines.map(line =>
    /^  \^ (\d+) \(site, cause\) pair\(s\), above the ceiling of (\d+), with \d+ definition\(s\)$/.exec(line)).find(Boolean);
  if (refusal) return refusalCeilingIdentity(lines, { total: Number(refusal[1]), ceiling: Number(refusal[2]) });
  if (lines.includes("  no runtime/node modules found -- this step checked nothing"))
    return [JSON.stringify(["no-runtime-modules"])];
  const panic = lines.map(line => /^  the emitter panicked on: ([\w-]+(?: [\w-]+)*)$/.exec(line)).find(Boolean);
  if (panic) return [...new Set(panic[1]!.split(" "))].sort().map(name => JSON.stringify(["emitter-panic", name]));

  const floor = lines.map(line => /^  \^ (\d+) definitions, below the floor of (\d+) -- code stopped being emitted$/.exec(line)).find(Boolean);
  if (floor) {
    const expected = lines.map(line => /^  (\d+) modules emitted, /.exec(line)).find(Boolean);
    const tallies = lines.flatMap(line => {
      const row = /^profile definitions: ([\w-]+) (\d+)$/.exec(line);
      return row ? [[row[1]!, Number(row[2])] as const] : [];
    });
    const [total, limit] = [Number(floor[1]), Number(floor[2])];
    if (!expected || tallies.length !== Number(expected[1]) ||
        new Set(tallies.map(([name]) => name)).size !== tallies.length ||
        total >= limit || total !== tallies.reduce((sum, [, count]) => sum + count, 0)) return;
    return [JSON.stringify(["definition-floor", limit, tallies.sort()])];
  }

  const expected = lines.map(line => /^  expected invalid HIR in: ([\w -]*)$/.exec(line)).find(Boolean);
  const actual = lines.map(line => /^  actually invalid in:     ([\w :\-]*)$/.exec(line)).find(Boolean);
  if (!expected || !actual) return;
  const known = new Set(expected[1]!.split(" ").filter(Boolean));
  const seen = new Set(actual[1]!.split(" ").filter(Boolean));
  const rows = [
    ...[...seen].filter(name => !known.has(name)).map(name => JSON.stringify(["unexpected-hir", name])),
    ...[...known].filter(name => !seen.has(name)).map(name => JSON.stringify(["missing-known-invalid-hir", name])),
  ];
  return rows.length ? rows.sort() : undefined;
}

/**
 * The interop step's failed projects (all.sh `interop`): one `  <project>  FAILED`
 * row each, which the `  N interop project(s) FAILED` line must count exactly.
 * A project whose lane ended without a verdict, a missing or repeated count, or a
 * repeated row proves no identity; never a partial one.
 */
export function interopFailureIdentity(text: string): string[] | undefined {
  const projects = new Set<string>();
  let counts = 0, expected = -1;
  for (const line of stripVTControlCharacters(text).split(/\r?\n/)) {
    if (/^  \S+ +FAILED: its lane ended without a verdict for it$/.test(line)) return;
    const row = /^  (\S+) +FAILED$/.exec(line);
    if (row) {
      if (projects.has(row[1]!)) return;
      projects.add(row[1]!);
      continue;
    }
    const count = /^  ([0-9]+) interop project\(s\) FAILED$/.exec(line);
    if (count) { counts++; expected = Number(count[1]); }
  }
  if (counts !== 1 || !projects.size || projects.size !== expected) return;
  return [...projects].sort().map(project => JSON.stringify(["failed", project]));
}

/** Interop projects the run skipped (an unreachable Mac or Windows), as the identity rows their failures would have. */
export function interopUnmeasuredSubjects(text: string): string[] {
  const rows = new Set<string>();
  for (const line of stripVTControlCharacters(text).split(/\r?\n/)) {
    const skipped = /^  (\S+) +skipped: /.exec(line);
    if (skipped) rows.add(JSON.stringify(["failed", skipped[1]!]));
  }
  return [...rows].sort();
}

/**
 * Per subject step, the identity rows the run did not measure. A rust-inputs
 * kind-only row marks a whole class of unmeasured subjects. A search aimed
 * at one of these cannot take the step's verdict as proof of it.
 */
export function readUnmeasuredSubjects(run: string, steps: readonly string[], read: RunText = runText): Record<string, string[]> {
  const unmeasured: Record<string, string[]> = {};
  if (!run) return unmeasured;
  for (const step of steps) {
    const rows = step === "interop" ? interopUnmeasuredSubjects(logOf(run, step, read))
      : step === "rust-inputs" ? readFailureFrame(run, step, read)?.unmeasuredKinds.map(kind => JSON.stringify([kind])) ?? [] : [];
    if (rows.length) unmeasured[step] = rows;
  }
  return unmeasured;
}

/**
 * The steps whose identity rows are stable subjects with no verdict or output
 * detail: a project, a test file, a path. A culprit search is aimed at the red
 * run's rows of these steps, so a probe red on other subjects is not red for
 * it (culprit.ts `aim`). Other steps may carry detail that a commit between
 * the culprit and the tip may change; those steps bisect on the step's verdict.
 */
export const SUBJECT_IDENTITY_STEPS: ReadonlySet<string> = new Set(["interop", "tooling", "gate-inputs", "rust-inputs"]);

const FRAMED_FAILURE_STEPS = new Set(["format", "rustfmt", "reformat", "example-refusals", "benches", "rust-inputs",
  "rc", "llvm-rc", "examples", "llvm", "jvm"]);

function readFailureFrame(run: string, step: string, read: RunText) {
  try { return framedFailureEvidence(step, logOf(run, step, read)); }
  catch (error) {
    console.error(`${run}: ${String(error)}`);
    return undefined;
  }
}

export function readFailureIdentities(run: string, steps: readonly string[], read: RunText = runText): Record<string, string[]> {
  const failures: Record<string, string[]> = {};
  for (const step of steps) {
    const identity = FRAMED_FAILURE_STEPS.has(step) ? readFailureFrame(run, step, read)?.rows
      : step === "tooling" ? readToolingIdentity(run, read)
      : step === "interop" ? interopFailureIdentity(logOf(run, step, read))
      : step === "gate-inputs" ? [...new Set([...logOf(run, step, read).matchAll(/^(.+) newly owes the full gate: /gm)].map(row => row[1]!))].sort()
      : (step === "profile" ? profileFailureIdentity : censusFailureIdentity)(logOf(run, step, read));
    if (identity?.length) failures[step] = identity;
  }
  return failures;
}

function readToolingIdentity(run: string, read: RunText): string[] | undefined {
  try { return toolingFailureIdentity(read(join(run, TOOLING_RAW_LOG)) ?? ""); } catch { return undefined; }
}

function readMeasurementHold(run: string, read: RunText): string | null {
  try { return read(join(run, MEASUREMENT_HOLD))?.trim() ?? null; }
  catch { return "the measurement hold receipt is unreadable"; }
}

/** What a run's summary says of each requested step; anything it cannot vouch for is held. */
export function readSummary(run: string, commit: string, requested: readonly string[], unrun: UnrunPolicy = PLATFORMS_UNRUN_OK, read: RunText = runText): Pick<Measurement, "steps" | "reasons" | "failures"> & { reason?: string } {
  const steps: Record<string, StepResult> = {}, reasons: Record<string, string> = {};
  const hold = (why: string) => { for (const name of requested) { steps[name] = "HELD"; reasons[name] = why; } return { steps, reasons }; };
  const held = readMeasurementHold(run, read);
  if (held !== null) return hold(held);
  let summary: Summary;
  try {
    const text = read(join(run, "summary.json"));
    if (text === null) return hold("the run wrote no summary");
    summary = JSON.parse(text) as Summary;
  } catch (error) { return hold(`unreadable summary: ${String(error)}`); }
  if (!summary.identities?.commit || !commit.startsWith(summary.identities.commit)) return hold(`the summary is of ${summary.identities?.commit ?? "no commit"}, not ${commit.slice(0, 12)}`);
  if (summary.environment?.canonical !== true) return hold("the run was not in the canonical environment");
  const by = new Map((summary.steps ?? []).map(step => [step.name, step]));
  for (const name of requested) {
    const step = by.get(name);
    if (!step) { steps[name] = "HELD"; reasons[name] = "not in the summary"; continue; }
    // A disk-full that only its output's text claimed is the verdict it failed
    // with: a red is measured again at the tip and the last green before
    // anything acts on it, which is its retry once the disk is back. Holding
    // it would hold a deterministic failure that prints the text forever.
    const verdict = textOnlyDiskFull(step.instrument)?.verdict ?? step.verdict;
    steps[name] = verdict === "PASS" || (verdict === "SKIPPED" && step.accepted) ? "PASS" : verdict === "FAIL" ? "FAIL" : "HELD";
    if (steps[name] !== "PASS") reasons[name] = `${verdict}${step.reason ? `: ${step.reason}` : ""}`;
    else if (PLATFORM_STEPS.has(name)) {
      const refused = unrunPlatforms(name, logOf(run, name, read), unrun).filter(platform => !platform.accepted);
      if (refused.length) {
        steps[name] = "HELD";
        const allowed = unrun.platforms.length ? `only ${unrun.platforms.join(" and ")}` : "no platform";
        reasons[name] = refused.map(p => `${p.platform} programs did not run, and ${unrun.policy} lets ${allowed} stay unrun: ${p.line}`).join("; ");
      }
    }
  }
  const failures = readFailureIdentities(run, requested.filter(name => steps[name] === "FAIL"), read);
  const interruption = gateInterruption(summary);
  return { steps, reasons, ...(Object.keys(failures).length ? { failures } : {}),
    ...(interruption.state === "held" || interruption.state === "report-failure" ? { reason: interruption.reason } : {}) };
}

/** The supervisor's terminal result takes precedence over any partial gate summary. */
export function readMeasuredRun(run: string, commit: string, steps: readonly string[], result: Pick<ReturnType<typeof spawnSync>, "status" | "signal">): Measurement {
  const held = readMeasurementHold(run, runText);
  if (held !== null) return heldMeasurement(commit, run, steps, held);
  if (result.status === 124) {
    return heldMeasurement(commit, run, steps, "full check run stopped at its run bound, and its hold receipt could not be written");
  }
  let interruption: string | null;
  try { interruption = runText(join(run, MEASUREMENT_INTERRUPTION))?.trim() ?? null; }
  catch { interruption = "the measurement interruption receipt is unreadable"; }
  if (interruption !== null || result.status === MEASUREMENT_INTERRUPTED_STATUS)
    return interruptedMeasurement(commit, run, interruption || "the measurement ended before its interruption cause could be recorded");
  if (result.signal) return interruptedMeasurement(commit, run, `measurement command ended by signal ${result.signal}`);
  const { reason, ...read } = readSummary(run, commit, steps);
  return { commit, run, ...read, ...measuredVerdict(read.steps, reason) };
}

/** A mixed probe keeps the candidate's step receipts beside the count
 * report. The two runner summaries remain the underlying observations. */
function combineProbe(candidate: Measurement, counts: Measurement, requested: readonly string[]): Measurement {
  if (candidate.verdict === "interrupted") return candidate;
  if (counts.verdict === "interrupted") return counts;
  const steps = { ...candidate.steps, ...counts.steps };
  const reasons = { ...candidate.reasons, ...counts.reasons };
  const outcome = measuredVerdict(steps, candidate.reason ?? counts.reason);
  const failures = { ...readFailureIdentities(candidate.run, Object.keys(candidate.steps).filter(step => steps[step] === "FAIL")),
    ...candidate.failures, ...counts.failures };
  const result = { commit: counts.commit, ...outcome, steps, reasons, ...(candidate.reused ? { reused: candidate.reused } : {}),
    ...(Object.keys(failures).length ? { failures } : {}) };
  if (outcome.reason) return { ...result, run: candidate.reason ? candidate.run : counts.run };
  const summaryOf = (run: string): Summary => {
    try { return JSON.parse(readFileSync(join(run, "summary.json"), "utf8")) as Summary; }
    catch { return {}; }
  };
  const sources = [candidate, counts].map(measurement => ({ measurement, summary: summaryOf(measurement.run) }));
  const rows = new Map(sources.flatMap(({ measurement, summary }) =>
    (summary.steps ?? []).map(row => [row.name, { ...row, origin: row.origin ?? { run: measurement.run } }] as const)));
  const run = join(counts.run, MIXED_PROBE_COMBINED);
  mkdirSync(run, { recursive: true });
  for (const { measurement } of sources) {
    for (const file of [...Object.keys(measurement.steps).map(step => `${step}.log`),
      ...(measurement.steps.tooling ? [TOOLING_RAW_LOG] : []), ...(measurement.steps.blockers ? [BLOCKERS_RAW_LOG] : []),
      ...(measurement === counts ? [NATIVE_COUNTS] : [])]) {
      const path = join(measurement.run, file);
      if (existsSync(path)) symlinkSync(relative(run, path), join(run, file));
    }
  }
  writeFileSync(join(run, "summary.json"), JSON.stringify({
    identities: sources[1]!.summary.identities ?? { commit: counts.commit },
    environment: { canonical: sources.every(({ summary }) => summary.environment?.canonical === true) },
    verdict: outcome.verdict, requested, executed: sources.flatMap(({ summary }) => summary.executed ?? []),
    wall_s: sources.reduce((sum, { summary }) => sum + (summary.wall_s ?? 0), 0),
    steps: requested.map(name => steps[name] === "HELD" || !rows.has(name)
      ? { name, verdict: steps[name] === "HELD" ? "NOT RUN" : steps[name], reason: reasons[name] } : rows.get(name)),
  }, null, 2) + "\n");
  return { ...result, run };
}

export type Gate = {
  /** Every step the commit's all.sh defines, and the wide ones its owed.mjs names. */
  steps(commit: string): { all: string[]; wide: string[] };
  /**
   * Run `steps` at `commit`; `label` names the run's folder. `rank` is the
   * run's place among the machine's work (ranks.ts), the full check's own
   * unless the controller names another: culprit probes and core runs
   * advancing stale verified outrank agents' work. It holds for this run only.
   */
  run(commit: string, steps: readonly string[], label: string, lastGreen?: RunRecord, options?: RunOptions): Measurement;
};
/**
 * `tooling`: the test files the `tooling` step runs, passed as the code-owned
 * NTS_TOOLING_FILES; a candidate whose collector takes no list runs every file.
 * `blockers`: fixture names a landing PASS must cover to answer this probe.
 * `countBase`: the snapshot the `native-counts` step compares with, or `seed`
 * for an explicit seeding, passed as the code-owned NTS_COUNT_BASE.
 * `countController`: the pinned controller revision for a culprit count probe.
 * `countSnapshot`: the fingerprint the count probe must actually read.
 * `countApprovals`: the pinned approval policy fingerprint for probe reuse.
 * The controller declares the protocol for this step even if the base is missing.
 */
export type RunOptions = { reuseLanding?: boolean; rank?: Priority; tooling?: readonly string[]; blockers?: readonly string[]; countBase?: string;
  countController?: string; countSnapshot?: string; countApprovals?: string; censusReverts?: readonly (string | RevertRange)[] };
type CountMode = { kind: "seed" } | { kind: "probe"; snapshot: string };

/** The rank every full-check run has unless its controller names another, and every candidate knows. */
export const FULL_CHECK_RANK: Priority = "full-check";

/** The work and controller code whose verdict may answer this particular start. */
export type MeasurementRequest = {
  version: 1;
  id: string;
  controller: string;
  commit: string;
  steps: readonly string[];
  label: string;
  lastGreen?: RunRecord;
  options: RunOptions & { rank: Priority };
};
export type MeasurementJob = { job: Job; request: MeasurementRequest };
type RecordedInterruption = Pick<Measurement, "commit" | "run" | "steps" | "reasons"> & {
  verdict: "held"; interrupted: true; reason: string; reused?: never; failures?: never;
};
type MeasurementOutcome = Outcome & { request: MeasurementRequest } & (
  { measurement: Measurement | RecordedInterruption; failure?: never } | { failure: string; measurement?: never }
);

const REQUEST = "measurement.request.json";
const OUTCOME = "measurement.outcome.json";
const WORKER = new URL("./measure.ts", import.meta.url);

export function newMeasurement(unit: string, runs: string, at: Date, { lastGreen, ...work }: Omit<MeasurementRequest, "version" | "id">): MeasurementJob {
  const id = randomUUID();
  const run = join(runs, `job-${work.label}-${work.commit.slice(0, 12)}-${id}`);
  return { job: newJob(unit, join(run, OUTCOME), at), request: { version: 1, id, ...work, ...(lastGreen ? { lastGreen } : {}) } };
}

/** The measurement worker's arguments: an optional named reclaim capability, then its request file. */
export function measurementArguments(argv: readonly string[]): { file: string; diskReclaim: string | null } {
  const rest = [...argv];
  const diskReclaim = rest[0]?.startsWith("--disk-reclaim=") ? rest.shift()!.slice("--disk-reclaim=".length) : null;
  const [file, ...extra] = rest;
  if (!file || extra.length || diskReclaim === "") throw Error("measure.ts needs [--disk-reclaim=<capability>] and its measurement request file");
  return { file, diskReclaim };
}

/** The measurement worker's unit. `diskReclaim` is the capability its supervisor reclaims with while a
 * candidate waits for disk (the production controller names the machine's pool), or null for none. */
export function measurementUnit(controller: string, active: MeasurementJob, node: string, diskReclaim: string | null): UnitSpec {
  const dir = dirname(active.job.outcome), file = join(dir, REQUEST);
  versionedRecord(file, 1, active.request);
  return {
    name: active.job.unit,
    rank: active.request.options.rank,
    cwd: controller,
    command: [hostTool("flock", process.env), "--shared", "--no-fork", `${controller}.lock`,
      node, join(controller, relative(fileURLToPath(new URL("../..", import.meta.url)), fileURLToPath(WORKER))),
      ...(diskReclaim === null ? [] : [`--disk-reclaim=${diskReclaim}`]), file],
    log: join(dir, "measurement.unit.log"),
  };
}

/** Publish a result or a worker error under the same request identity. */
function completeMeasurementJob(active: MeasurementJob, work: () => Measurement): void {
  const { job, request } = active;
  let measurement: Measurement;
  try { measurement = work(); }
  catch (error) {
    if (isCommandExit(error)) throw error;
    const failure = String(error);
    try { writeOutcome(job.outcome, { status: 1, request, failure: failure.trim() ? failure : "worker failed without a diagnostic" }); }
    catch (publication) { throw new AggregateError([error, publication], `could not publish measurement failure at ${job.outcome}`); }
    throw error;
  }
  // Keep the v1 step list and held verdict. The reader at 56a232013ff8
  // requires a verdict for each requested step and prints its held reason as
  // "<step>: interrupted: <cause>". The marker lets current readers recover
  // the run-level interruption from the same receipt.
  const recorded = measurement.verdict === "interrupted"
    ? recordInterruption(measurement.commit, measurement.run, request.steps, measurement.reason) : measurement;
  writeOutcome(job.outcome, { status: 0, request, measurement: recorded });
}

function measureRequest(request: MeasurementRequest, controller: string | null, gate: Gate): Measurement {
  if (!controller || controller !== request.controller) throw Error(`measurement controller code ${controller} does not match request ${request.controller}`);
  return gate.run(request.commit, request.steps, request.label, request.lastGreen, request.options);
}

/** A worker publishes only after the gate has returned and drained under its own unit. */
export function runMeasurementJob(active: MeasurementJob, controller: string | null, gate: Gate): void {
  completeMeasurementJob(active, () => measureRequest(active.request, controller, gate));
}

/** The unit boundary is authoritative. Conflicting receipts hold every requested step. */
export function measurementResult(active: MeasurementJob, units: Units, now: Date, startError?: string): Measurement | null {
  const { job, request } = active;
  if (units.running(job.unit)) return null;
  const run = dirname(job.outcome);
  const hold = (reason: string) => heldMeasurement(request.commit, run, request.steps, `measurement unit ${job.unit} ${reason}`);
  const malformed = (reason: string) => hold(`has malformed outcome ${job.outcome}: ${reason}`);
  let outcome: MeasurementOutcome | null;
  try { outcome = readOutcome<MeasurementOutcome>(job.outcome); }
  catch (error) { return malformed(String(error)); }
  if (!outcome) {
    if (startError) return hold(`did not start: ${startError}`);
    return interruptedMeasurement(request.commit, run, `measurement unit ${job.unit} is gone and wrote no outcome`);
  }
  job.ended = now.toISOString();
  if (!isDeepStrictEqual(outcome.request, request)) return malformed(`outcome that does not match request ${request.id}`);
  if (typeof outcome.at !== "string" || !Number.isFinite(Date.parse(outcome.at))) return malformed("invalid completion timestamp");
  if (outcome.status === 1 && outcome.measurement === undefined && typeof outcome.failure === "string" && outcome.failure.trim()) {
    job.ended = outcome.at;
    return hold(`failed: ${outcome.failure}`);
  }
  const m = outcome.measurement;
  const record = (value: unknown) => !!value && typeof value === "object" && !Array.isArray(value);
  const strings = (value: unknown) => Array.isArray(value) && value.every(item => typeof item === "string");
  const incomplete = () => malformed(`incomplete worker result for request ${request.id}`);
  if (outcome.status !== 0 || outcome.failure !== undefined || !m || m.commit !== request.commit
      || typeof m.run !== "string" || !record(m.steps) || !record(m.reasons)) return incomplete();
  if ("interrupted" in m) {
    const invalid = () => malformed(`invalid interruption for request ${request.id}`);
    if (m.interrupted !== true || m.verdict !== "held" || typeof m.reason !== "string" || !m.reason.trim()
        || m.reused !== undefined || m.failures !== undefined) return invalid();
    const expected = recordInterruption(m.commit, m.run, request.steps, m.reason);
    if (!isDeepStrictEqual(m.steps, expected.steps) || !isDeepStrictEqual(m.reasons, expected.reasons)) return invalid();
    job.ended = outcome.at;
    return interruptedMeasurement(m.commit, m.run, m.reason);
  }
  const matches = m.verdict === "interrupted" ? typeof m.reason === "string" && !!m.reason.trim()
      && !Object.keys(m.steps).length && !Object.keys(m.reasons).length && m.reused === undefined && m.failures === undefined
      : (m.reason === undefined || typeof m.reason === "string" && !!m.reason.trim())
        && Object.keys(m.steps).length === request.steps.length
        && request.steps.every(step => ["PASS", "FAIL", "HELD"].includes(m.steps[step]!)) && m.verdict === measuredVerdict(m.steps, m.reason).verdict;
  if (!matches) return incomplete();
  if (Object.values(m.reasons).some(reason => typeof reason !== "string")) return malformed("measurement.reasons must contain string reasons");
  if (m.reused !== undefined && (!strings(m.reused) || m.reused.some(step => m.steps[step] !== "PASS"))) {
    return malformed("measurement.reused must be an array of passing step names");
  }
  if (m.failures !== undefined && (!record(m.failures) || !Object.values(m.failures).every(strings))) {
    return malformed("measurement.failures must map step names to arrays of strings");
  }
  job.ended = outcome.at;
  return m;
}

function heldMeasurement(commit: string, run: string, steps: readonly string[], reason: string) {
  return { commit, run, steps: Object.fromEntries(steps.map(step => [step, "HELD" as const])),
    reasons: Object.fromEntries(steps.map(step => [step, reason])), verdict: "held" as const };
}

function recordInterruption(commit: string, run: string, steps: readonly string[], reason: string): RecordedInterruption {
  return { ...heldMeasurement(commit, run, steps, `interrupted: ${reason}`), interrupted: true, reason };
}

function interruptedMeasurement(commit: string, run: string, reason: string): Measurement {
  return { commit, run, steps: {}, reasons: {}, verdict: "interrupted", reason };
}

const stamp = () => new Date().toISOString().replace(/[-:]/g, "").replace(/\.\d+Z$/, "Z");

/** The floor of a run's stall bound and, over the machine's width, its CPU bound. */
export const RUN_BOUND_FLOOR_S = 15 * 60;
export const RUN_LIFECYCLE_FLOOR_S = 3 * RUN_BOUND_FLOOR_S;

/**
 * A run's bounds (measure-command.ts). Its stall bound is three times the last
 * canonical green run's wall, at least fifteen minutes; before there is one,
 * three times the longest measured step's wall. Its lifecycle bound, the time
 * with no step running and no step event outside its own waits, is its stall
 * bound, at least three times that floor: a cold release build (about twenty
 * minutes), which runs before any step, fits a run whose steps are short. A
 * runner that publishes no lifecycle (run-lifecycle.ts) has none; the launch
 * drops it then. Its CPU bound is three times
 * that same run's measured CPU, at least fifteen minutes of the whole machine
 * (a cold release build fits); without that run's measured CPU, three times
 * the summed baseline CPU of the requested steps. A requested step with no
 * baseline row, a new one, gives the CPU bound no basis: that run has none,
 * and its stall bound and each step's own bound still hold. Once a green run
 * has executed the new step, its measured CPU includes it, so a run made
 * heavier by a new step is never held by a CPU bound it was not measured
 * against.
 */
export function fullCheckBound(lastGreen: RunRecord | undefined, steps: readonly string[], baseline: string, width: number): RunBounds {
  let wall: number | undefined, cpu: number | undefined;
  if (lastGreen) {
    try {
      const summary = JSON.parse(readFileSync(join(lastGreen.run, "summary.json"), "utf8")) as Summary;
      if (summary.verdict === "green" && summary.environment?.canonical === true &&
          summary.identities?.commit && lastGreen.commit.startsWith(summary.identities.commit) &&
          (!summary.executed || [...summary.executed].sort().join(" ") === [...steps].sort().join(" ")) &&
          typeof summary.wall_s === "number" && Number.isFinite(summary.wall_s) && summary.wall_s > 0) {
        wall = summary.wall_s;
        const progress = readMeasurementProgress(lastGreen.run);
        if (progress && !progress.live && progress.held === null && progress.cpu_s > 0) cpu = progress.cpu_s;
      }
    } catch { /* There may be no history, or its run has been pruned. */ }
  }
  const costs = readStepBaseline(baseline);
  wall ??= Math.max(0, ...steps.map(step => costs.get(step)?.wall ?? 0));
  if (cpu === undefined && steps.every(step => costs.has(step))) cpu = steps.reduce((sum, step) => sum + costs.get(step)!.cpu, 0);
  if (!Number.isSafeInteger(width) || width <= 0) throw new Error(`a full-check CPU bound needs the machine's width, not ${String(width)}`);
  const stall_s = Math.ceil(Math.max(RUN_BOUND_FLOOR_S, 3 * wall));
  return {
    stall_s, lifecycle_s: Math.max(stall_s, RUN_LIFECYCLE_FLOOR_S),
    cpu_s: cpu === undefined ? null : Math.ceil(Math.max(RUN_BOUND_FLOOR_S * width, 3 * cpu)),
  };
}

type CensusRevertDelta = { files: string[]; unavailable?: string };

/** Completed observations of an immutable history outlive measurement runs. */
export function cachedCensusRevert(home: string, inverse: string | RevertRange, observe: () => CensusRevertDelta): CensusRevertDelta {
  const endpoints = typeof inverse === "string" ? [inverse] : [inverse.parent, inverse.tip];
  if (!endpoints.every(sha => /^(?:[0-9a-f]{40}|[0-9a-f]{64})$/.test(sha))) throw Error(`invalid census revert endpoints: ${endpoints.join(" ")}`);
  const culprit = endpoints.join("-");
  const file = join(home, "census-reverts", culprit + ".json");
  try {
    const seen = JSON.parse(readFileSync(file, "utf8")) as CensusRevertDelta & { version: number; culprit: string };
    assertStateVersion(seen, 1, file);
    if (seen.version !== 1 || seen.culprit !== culprit || (seen.unavailable !== undefined && typeof seen.unavailable !== "string"))
      throw Error(`invalid census revert observation: ${file}`);
    const { files } = parseFullGateRecord({ version: 1, files: seen.files });
    return { files, ...(seen.unavailable ? { unavailable: seen.unavailable } : {}) };
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error;
  }
  const seen = observe();
  versionedRecord(file, 1, { version: 1, culprit, ...seen });
  return seen;
}

/** The production gate: pinned.sh from the controller's tree, measuring in the full check's. */
export function pinnedGate(layout: Layout, controller: string, log: (line: string) => void, options:{
  nodeInstallations?:string;env?:NodeJS.ProcessEnv;owned?:Readonly<Record<string,string>>;landingHome?:string;
  verdictStore?: Pick<VerdictStore, "read">;
  host?:HostObservations;pin?:typeof nodePin;
  /** The capability the supervisor reclaims with while its candidate waits for disk: the machine's pool
   * (MACHINE_DISK_RECLAIM) from the production controller, a private pool's capability file from a test,
   * absent for none (measure-command.ts). */
  diskReclaim?:string|null;
}={}): Gate {
  const pinned = join(controller, "tooling/gate/pinned.sh");
  const host=()=>options.host??hostObservations({...options.env??process.env,...options.owned});
  const pin=options.pin??nodePin;
  const source = { root: controller, env: options.env };
  const git = new Git(controller, options.env);
  const policyForCandidate = (commit: string, steps: readonly string[], policy: InventoryPolicy): InventoryPolicy => {
    if (!steps.includes("tooling-types") || !hasInventoryWriters(source, commit)) return policy;
    const reader = "tooling/gate/landing-inventory-output.ts";
    const scoped = git.try(["grep", "-qF", "export const INVENTORY_POLICY_STEPS =", commit, "--", reader]);
    if (scoped.status === 0) return policy;
    if (scoped.status !== 1) throw Error(`could not identify the inventory policy reader at ${commit}: ${scoped.stderr.trim()}`);
    // Historical readers treat a census policy as a gate-wide grant. Give those
    // readers the same diagnostic record they would have read at this commit.
    // Remove this once all supported culprit replay bases support policy scopes.
    const types = committedInventory(source, commit, INVENTORY_PATHS["tooling-types"]);
    return { ...policy, baseline: { ...policy.baseline, "tooling-types": types } };
  };
  /** `label` names the run's kind: its peak is kept under that kind's key (measure-command.ts's runKey). */
  const launch = (commit: string, run: string, label: string, steps: readonly string[], bounds?: RunBounds, probeContract = false, rank: Priority = FULL_CHECK_RANK, tooling?: readonly string[], countBase?: string, countMode?: CountMode, inventory?: InventoryPolicy) => {
    mkdirSync(run, { recursive: true });
    const selected = nodeToolchain(pin(controller, commit), options.env ?? process.env, options.nodeInstallations);
    // Hold pinned.sh's existing tree lock through setup, candidate import and
    // execution, so no other user of this tree can change the imported code.
    const lock = GateResource.tryAcquire(layout.tree + '.lock');
    if (!lock) throw Error('full-check gate tree is in use: ' + layout.tree);
    const launcher = launcherEnvironment(selected.env);
    const owned = {
      ...options.owned,
      ...fullOwned({ candidate: false, commit, label: 'MAIN', run, tree: layout.tree, target: layout.target }, steps),
      NTS_GATE_LOCK_FD: '8', CARGO_TARGET_DIR: layout.target,
      NTS_BIN: join(layout.target, 'release/nts'), NTS_SUITE_BIN: join(layout.target, 'release/nts-suite'),
      // Setup reserves nothing, and runs at the rank every candidate knows;
      // the measured run waits its turn in the machine's memory line at its
      // own rank, admitted by this code before it starts (measure-command.ts),
      // and reserves in a ledger of its own (`ranked` below).
      NTS_MEMORY_PRIORITY: FULL_CHECK_RANK,
    };
    let out: number | undefined;
    try {
      return withCargoConfigurationSync([layout.tree,join(run,'tmp')],selected.env,guard=>{
      out = openSync(join(run, 'full-check.log'), 'a');
      // Setup's normalization is a short-lived child, never the controller.
      // The measured tree does not exist until pinned.sh has linked its inputs.
      const prepared = spawnSync('sh', [pinned, commit], {
        cwd: controller, env: { ...launcher, ...owned, NTS_GATE_SETUP_ONLY: '1' },
        stdio: ['ignore', out, out, 'ignore', 'ignore', 'ignore', 'ignore', 'ignore', lock.fd],
      });
      if (prepared.status !== 0 || prepared.error || prepared.signal) return prepared;
      // Checkout may introduce configuration. Refuse it before importing or
      // executing any historical code, then retain the guard through drain.
      guard.verify();
      if (probeContract) {
        const helper = join(layout.tree, "tooling/gate/verdict-contract.ts");
        if (!existsSync(helper)) throw Error("candidate has no portable landing verdict contract");
        return candidateCommand(selected.node, {
          tree: layout.tree, run, owned, standalone: true, discardTemporary: true,
          command: [selected.node, helper, join(run, "verdict-contract.json")],
        }, launcher, { output: out, treeLock: lock.fd });
      }
      if (bounds === undefined) return prepared;
      // A runner older than its step lifecycle publishes none to bound.
      if (!countMode && !existsSync(join(layout.tree, "tooling/gate/run-lifecycle.ts"))) bounds = { ...bounds, lifecycle_s: null };
      // A candidate's own ledger reads the rank: one that predates the rank
      // asked for would refuse it, so ask the candidate's own table first.
      let placed = rank;
      if (rank !== FULL_CHECK_RANK) {
        const ranksModule = join(layout.tree, "tooling/gate/ranks.ts");
        let known: readonly string[] = [];
        if (existsSync(ranksModule)) {
          const rankRun = join(run, "ranks"), receipt = join(rankRun, "priorities.json");
          mkdirSync(rankRun, { recursive: true });
          const asked = candidateCommand(selected.node, {
            tree: layout.tree, run: rankRun, owned: { ...owned, NTS_GATE_RUN_DIR: rankRun },
            standalone: true, discardTemporary: true,
            command: [selected.node, "--input-type=module", "-e",
              'import {writeFileSync} from "node:fs";const {PRIORITIES}=await import(process.argv[1]);writeFileSync(process.argv[2],JSON.stringify(PRIORITIES));',
              pathToFileURL(ranksModule).href, receipt],
          }, launcher, { output: out, treeLock: lock.fd });
          if (asked.status !== 0 || asked.error || asked.signal) return asked;
          known = JSON.parse(readFileSync(receipt, "utf8")) as string[];
        }
        if (!known.includes(rank)) {
          log(`${commit.slice(0, 12)} predates the ${rank} rank; measuring it at ${FULL_CHECK_RANK}`);
          placed = FULL_CHECK_RANK;
        }
      }
      // The tooling step narrowed to the files the caller names. An owned
      // value is never an experiment, and a collector that takes no list
      // (before tooling-discovery.ts `collectorArguments`) ignores it and
      // runs every file.
      const toolingFiles = tooling?.length && steps.includes("tooling") ? [...tooling].sort().join("\n") : undefined;
      // A historical runner validates its own slice grammar. Ask that version
      // to construct the boundary, using its canonical environment and Node,
      // inside the enclosing tooling run or the chosen rank's slice.
      // Every slice grammar since #633 accepts the rank slice names.
      const parentSlice = launcher.NTS_TOOLING_SLICE ?? RANK_SLICES[placed];
      const namingModule = join(layout.tree, "tooling/gate/tooling-slice.ts");
      let slice: string;
      if (existsSync(namingModule)) {
        const namingRun = join(run, "slice-name"), receipt = join(run, "tooling-slice");
        const namingHost = { ...launcher };
        delete namingHost.NTS_TOOLING_SLICE;
        const named = candidateCommand(selected.node, {
          tree: layout.tree, run: namingRun, owned: { ...owned, NTS_GATE_RUN_DIR: namingRun },
          standalone: true, discardTemporary: true,
          command: [selected.node, "--input-type=module", "-e",
            'import {writeFileSync} from "node:fs";const {newToolingSlice}=await import(process.argv[1]);writeFileSync(process.argv[3],newToolingSlice(false,JSON.parse(process.argv[2])));',
            pathToFileURL(namingModule).href, JSON.stringify({ NTS_TOOLING_SLICE: parentSlice }), receipt],
        }, namingHost, { output: out, treeLock: lock.fd });
        if (named.status !== 0 || named.error || named.signal) return named;
        slice = toolingSlice({ NTS_TOOLING_SLICE: readFileSync(receipt, "utf8") })!;
      } else slice = newToolingSlice(false, { NTS_TOOLING_SLICE: parentSlice }, placed);
      const namedParent = `${slice.slice(0, slice.lastIndexOf("-"))}.slice`;
      if (namedParent !== parentSlice || rankOfSlice(slice) !== rankOfSlice(parentSlice)) {
        throw new Error(`measurement slice ${slice} must be a direct child of ${parentSlice}`);
      }
      // Its own ledger and disk capability in its run folder (a test's owned
      // ones stand): no stale file of a machine ledger and no pool tree holds
      // it, and the controller has admitted it (measure-command.ts).
      const ranked = { ...owned, NTS_MEMORY_PRIORITY: placed, NTS_MEMORY_LEDGER: candidateLedger(options.owned, run), NTS_DISK_CAPACITY: candidateDiskCapacity(options.owned, run) };
      const countEnvironment = steps.includes(NATIVE_COUNTS) ? {
        NTS_COUNT_PROTOCOL: NATIVE_COUNT_PROTOCOL, ...(countBase ? { NTS_COUNT_BASE: countBase } : {}),
      } : {};
      const inventoryEnvironment: Record<string, string> = {};
      if (inventory) {
        const policy = inventoryPolicyPath(run);
        versionedRecord(policy, 1, { version: 1, ...policyForCandidate(commit, steps, inventory) });
        inventoryEnvironment[INVENTORY_POLICY] = policy;
      }
      const measure = fileURLToPath(new URL("./measure-command.ts", import.meta.url));
      // Reclamation is a deletion capability: only one the caller names, never one inferred from absence.
      const reclaim = options.diskReclaim ?? null;
      log(`full check run bounds: stalled ${bounds.stall_s} s, ${bounds.lifecycle_s === null ? "no lifecycle bound (the runner publishes none)" : `no step progress ${bounds.lifecycle_s} s`}, `
        + `${bounds.cpu_s === null ? "no CPU bound (no measured basis)" : `CPU ${bounds.cpu_s} cpu-s`}; at the ${placed} rank; logs ${run}`);
      const countArguments = countMode?.kind === "probe" ? ["--count-probe", join(controller, COUNT_PROBE_ENTRY), countMode.snapshot]
        : countMode?.kind === "seed" ? ["--count-seed"] : [];
      // The supervisor admits the run before the candidate reads its request.
      // Pinned setup has already created the request's target.
      const history = dirname(historyFile(owned));
      try { mkdirSync(history); }
      catch (error) {
        if ((error as NodeJS.ErrnoException).code !== "EEXIST" || !statSync(history, { throwIfNoEntry: false })?.isDirectory()) {
          throw new Error(`full check ${label} scheduling history ${history}: ${String(error)}`);
        }
      }
      const observations = {
        ...Object.fromEntries(HOST_OBSERVATION_ENVIRONMENT
          .filter(name => name !== "NTS_GATE_COSTS_DIR" && options.owned?.[name] !== undefined)
          .map(name => [name, options.owned?.[name]])),
        // The supervisor reads the candidate's wait records, including when
        // the launcher and candidate use different disk namespaces.
        NTS_DISK_CAPACITY: ranked.NTS_DISK_CAPACITY,
      };
      return candidateCommand(selected.node, {
        tree: layout.tree, run, owned: { ...ranked, NTS_TOOLING_SLICE: slice, ...(toolingFiles ? { NTS_TOOLING_FILES: toolingFiles } : {}),
          ...countEnvironment, ...inventoryEnvironment, [ACCEPTED_BASE]: commit }, standalone: true,
        command: ['sh', pinned, '--environment-ready', ...countArguments, commit],
      }, launcher, { output: out, treeLock: lock.fd, supervisor: [selected.node, measure, String(bounds.stall_s), bounds.lifecycle_s === null ? "none" : String(bounds.lifecycle_s),
        bounds.cpu_s === null ? "none" : String(bounds.cpu_s), run, slice, placed, runKey(label), `--history=${history}`,
        `--observations=${JSON.stringify(observations)}`, `--disk-census=${layout.diskCensus}`,
        ...(reclaim === null ? [] : [`--disk-reclaim=${reclaim}`])] });
      });
    } finally {
      // After the run, still under the gate-tree lock its builds ran in:
      // evict incremental state the last builds did not use. It never
      // throws, so the run's verdict stands whatever it finds.
      try { retainTarget(layout.target, { host: host(), log }); }
      catch (error) { log(`incremental retention failed: ${String(error)}; the run's verdict stands`); }
      finally { if (out !== undefined) closeSync(out); lock.close(); }
    }
  };
  const measure = (commit: string, steps: readonly string[], label: string, lastGreen?: RunRecord, rank: Priority = FULL_CHECK_RANK, tooling?: readonly string[], countBase?: string, inventory?: InventoryPolicy, ownedRun?: { path: string; snapshot?: string }): Measurement => {
    if (!steps.length) throw new Error("no steps to run: an empty NTS_GATE_STEPS is every step");
    const run = ownedRun?.path ?? join(layout.runs, measurementRunName(label, commit, stamp()));
    log(`measuring ${steps.join(" ")} at ${commit.slice(0, 12)}; logs ${run}`);
    let result:ReturnType<typeof spawnSync>;
    try {
      const file = join(controller, "tooling/gate/times.tsv");
      const bounds = fullCheckBound(lastGreen, steps, existsSync(file) ? readFileSync(file, "utf8") : "", host().machineWidth());
      const countMode: CountMode | undefined = ownedRun?.snapshot ? { kind: "probe", snapshot: ownedRun.snapshot }
        : label === "count-seed" && steps.length === 1 && steps[0] === NATIVE_COUNTS && countBase === "seed" ? { kind: "seed" } : undefined;
      result = launch(commit, run, label, steps, bounds, false, rank, tooling, countBase, countMode, inventory);
    }
    catch(error) {
      const reason=String(error);log(reason);
      return heldMeasurement(commit, run, steps, reason);
    }
    if (result.error) log(`the measured gate did not start: ${result.error.message}`);
    return readMeasuredRun(run, commit, steps, result);
  };
  const censusPolicy = (commit: string, inverses: readonly (string | RevertRange)[], rank: Priority): InventoryPolicy => {
    const observe = (revision: string) => {
      const baseline = committedInventory(source, revision, FULL_GATE_RECORD);
      const seen = measure(revision, ["gate-inputs"], "inventory-revert", undefined, rank, undefined, undefined,
        { [INVENTORY_POLICY_STEPS]: ["gate-inputs"], baseline: { "gate-inputs": baseline }, emit: true, observe: true });
      if (seen.verdict !== "green") throw Error(`could not observe gate-inputs at ${revision}: ${seen.reason ?? seen.reasons["gate-inputs"] ?? seen.verdict}; logs ${seen.run}`);
      try { return checkedInventoryOutput(seen.run, "gate-inputs").body; }
      catch (error) { throw Error(`no read-only census at ${revision}: ${String(error)}; logs ${seen.run}`); }
    };
    let baseline = committedInventory(source, commit, FULL_GATE_RECORD);
    const unavailable: string[] = [];
    for (const inverse of inverses) {
      const delta = cachedCensusRevert(layout.home, inverse, () => {
        const tip = typeof inverse === "string" ? inverse : inverse.tip;
        const parent = typeof inverse === "string" ? git.commit(`${tip}^1`) : inverse.parent;
        if (!parent) throw Error(`cannot observe the census before ${tip}: it has no parent`);
        const obsolete = [parent, tip].find(revision => !hasInventoryWriters(source, revision));
        return obsolete ? { files: [], unavailable: `${obsolete.slice(0,12)} predates the census writer and grants no fallback allowance` }
          : { files: fullGateRetirements(observe(parent), observe(tip)) };
      });
      if (delta.unavailable) unavailable.push(delta.unavailable);
      if (delta.files.length) baseline = restoreFullGateAllowances(baseline, delta.files);
    }
    const unavailableRevert = unavailable.join("; ");
    if (unavailableRevert) log(unavailableRevert);
    return { [INVENTORY_POLICY_STEPS]: ["gate-inputs"], baseline: { "gate-inputs": baseline }, emit: true, ...(unavailableRevert ? { unavailableRevert } : {}) };
  };
  return {
    // The commit's own lists, read in the tree pinned.sh sets up for it
    // (NTS_GATE_SETUP_ONLY: checked out, inputs linked, nothing built).
    steps(commit) {
      const setup = join(layout.runs, `setup-${commit.slice(0, 12)}-${stamp()}`);
      const ready = launch(commit, setup, "setup", []);
      if (ready.status !== 0) throw new Error(`pinned.sh could not set ${commit.slice(0, 12)} up (exit ${ready.status}); see ${setup}`);
      const selected=nodeToolchain(pin(layout.tree),options.env??process.env,options.nodeInstallations);
      const result=withCargoConfigurationSync([layout.tree,join(setup,'tmp')],selected.env,()=>{
      const list = spawnSync("sh", ["tooling/gate/all.sh", "--list"], { cwd: layout.tree, env:selected.env, encoding: "utf8" });
      if (list.status !== 0) throw new Error(`all.sh --list at ${commit.slice(0, 12)}: ${list.stderr.trim()}`);
      const wide = spawnSync(selected.node, ["--input-type=module", "-e", 'const { WIDE } = await import("./tooling/gate/owed.mjs"); process.stdout.write(JSON.stringify([...WIDE]))'], { cwd: layout.tree, env:selected.env, encoding: "utf8" });
      if (wide.status !== 0) throw new Error(`owed.mjs's WIDE at ${commit.slice(0, 12)}: ${wide.stderr.trim()}`);
      return { all: list.stdout.split("\n").filter(Boolean), wide: JSON.parse(wide.stdout) as string[] };
      });
      rmSync(setup, { recursive: true, force: true });
      return result;
    },
    run(commit, steps, label, lastGreen, reuse) {
      const rank = reuse?.rank ?? FULL_CHECK_RANK;
      const plan = probeInstruments(steps, reuse?.countController);
      const countRun = plan.counts.length ? join(layout.runs, `${label}-${commit.slice(0, 12)}-${stamp()}-counts`) : undefined;
      const evidenceRun = countRun ? join(countRun, "evidence") : join(layout.runs, `${label}-evidence-${commit.slice(0, 12)}-${stamp()}`);
      let inventory: InventoryPolicy | undefined;
      if (steps.includes("gate-inputs") && reuse?.censusReverts?.length) {
        try { inventory = censusPolicy(commit, reuse.censusReverts, rank); }
        catch (error) {
          const reason = String(error);
          log(reason);
          return heldMeasurement(commit, evidenceRun, steps, reason);
        }
      }
      const measureAt = (execute: readonly string[], previous?: RunRecord) => {
        const ran = measure(commit, execute, label, previous, rank, reuse?.tooling, reuse?.countBase, inventory,
          countRun ? { path: join(countRun, MIXED_PROBE_CANDIDATE) } : undefined);
        if (ran.verdict !== "interrupted" && inventory?.unavailableRevert && ran.steps["gate-inputs"] === "FAIL") {
          ran.steps["gate-inputs"] = "HELD";
          ran.reasons["gate-inputs"] = inventory.unavailableRevert;
          if (!ran.reason) ran.verdict = verdictOf(ran.steps);
        }
        return ran;
      };
      const measureCandidate = (requested: readonly string[]) => {
        if (!reuse?.reuseLanding) return measureAt(requested, lastGreen);
        let contract: VerdictContract, tree: string;
        try {
          const probe = launch(commit, evidenceRun, "evidence", [], undefined, true);
          if (probe.error || probe.signal || probe.status !== 0) throw Error(`candidate contract probe failed; see ${evidenceRun}`);
          const value: unknown = JSON.parse(readFileSync(join(evidenceRun, "verdict-contract.json"), "utf8"));
          if (!validContract(value)) throw Error("candidate contract probe wrote an invalid identity");
          contract = value;
          tree = treeOf({ root: layout.tree, env: options.env }, commit);
        } catch (error) {
          log(`core landing reuse unavailable: ${String(error)}`);
          return measureAt(requested, lastGreen);
        }
        return measureWithLanding({
          home: options.landingHome ?? LANDING_HOME, commit, tree, contract,
          requested, blockers: reuse.blockers, evidenceRun, lastGreen, log, measure: measureAt, verdictStore: options.verdictStore,
        });
      };
      if (!countRun) return measureCandidate(plan.candidate);
      if (git.commit("HEAD") !== reuse?.countController || !reuse?.countBase || reuse.countBase === "seed" || !reuse.countSnapshot)
        return heldMeasurement(commit, evidenceRun, steps, "culprit count probes need their pinned controller revision and a verified comparison base");
      const candidate = plan.candidate.length ? measureCandidate(plan.candidate) : undefined;
      if (candidate?.verdict === "interrupted") return candidate;
      const counts = measure(commit, plan.counts, label, lastGreen, rank, undefined, reuse.countBase, undefined,
        { path: countRun, snapshot: reuse.countSnapshot });
      return candidate ? combineProbe(candidate, counts, steps) : counts;
    },
  };
}

runAsCommand(import.meta.url, () => {
  const { file, diskReclaim } = measurementArguments(process.argv.slice(2));
  const request = JSON.parse(readFileSync(file, "utf8")) as MeasurementRequest;
  const job = newJob("", join(dirname(file), OUTCOME), new Date());
  completeMeasurementJob({ job, request }, () => {
    if (request.version !== 1 || !request.steps.length || !PRIORITIES.includes(request.options.rank)) {
      throw Error(`invalid measurement request ${file}`);
    }
    const controller = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
    return measureRequest(request, new Git(controller).commit("HEAD"), pinnedGate(defaultLayout(), controller, console.log, { diskReclaim }));
  });
});
