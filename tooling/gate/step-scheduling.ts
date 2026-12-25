import {assertWritableState,futureStateVersion,type FutureStateVersionError} from './state-version.ts';
import {lockStateFile as lockHistory,STATE_LOCK_WAIT_SECONDS as LOCK_WAIT_SECONDS} from './state-file.ts';
import {fileLockDeadline,lockFileSync} from '../differential/file-lock.ts';
import {STEP_CPU_MEASURE,currentStepCpu} from './step-time.ts';
import {hasLegacyAggregate,RUST_TEST_COMMON,RUST_TEST_NATIVE} from './narrowed-steps.ts';
// Scheduling history is an optimization. Missing or corrupt history uses the
// committed baseline; it never changes which checks run or their verdicts.
//
// **One history of what each step costs, per target**: `steps-v10.json` in
// <target>/gate-costs (NTS_GATE_COSTS_DIR, where a test's code names its own).
// For each step, the CPU seconds its checks took when they last passed, and
// the memory its last few runs held at most; beside the steps, by key, the
// whole peaks of jobs admitted outside any step (job-admission.ts's
// `admitJob`, `admit.ts --key`): an agent's build, a census run by hand. Every
// canonical gate run writes it, every job writes its own, and every run reads
// it. It is per target because a step's costs depend on its tree's build
// cache: a warm build takes seconds and little memory, a cold one forty
// minutes and gigabytes.
//
// **Steps start by their work, not by their last wall time.** A step's work is
// the CPU seconds its checks took; divided by the slots it can use, it is the
// time the step needs once it has them. Wall time is the wrong measure to rank
// by, because it records when a step started and what ran beside it: a step
// started late meets less contention, measures short, and is started late
// again. On 2026-11-06 the three TypeScript steps that replaced
// typescript-cases started 15 to 23 minutes into a 33-minute gate that way,
// where the one step had started at 37 s.
//
// **Memory is measured, never reserved.** A peak is the most a step's slice
// held, sampled per unit of the step: the whole step for a fixed step, one
// token for an elastic one, with the tokens it held at most beside it; a job
// keeps whole peaks. The last KEPT_PEAKS observations are kept, and the
// largest of them is the key's measured peak (`measuredPeak`). A step's
// forecast at the width it starts with is `stepForecast`: a fixed step's
// measured peak; for an elastic step, the largest whole peak its kept runs
// held when any of them held its full width, since a run at full width is
// direct evidence, and its per-token peak times that width only without one.
// An elastic step's workers all start at once, so most of what it holds does
// not grow with its tokens: a run that peaked at three tokens, scaled to
// eight, forecasts two to three times what eight held (docs/records, #1678).
// A peak an older history kept without its tokens scales by the width. The
// forecast has two readers: the line's growth still to come (live-admission.ts:
// a started job's peak less what it holds now), and a step's runaway cap
// (`runawayBound`: twice its forecast). Nothing waits for memory by it, and
// nothing is held for it. There is no declared number anywhere: the step
// table names none.
//
// **Admission falls back to the machine's histories** (`admissionPeaks`). A
// tree that has never measured a key (a new pool tree's first run, a job key
// first used there, or a step it never runs whole: a landing narrows
// `tooling`, and a narrowed step's observations stay out of its history)
// still runs beside trees that have. Each history that is written names
// itself in its line's register (`shareHistory`: `<line>/histories-v2/`, one
// file per history). The full check names its candidates' history in the
// machine's line, since a candidate's own code waits in a line of its own.
// Naming and removal are ordered by the register's lock
// (`<line>/histories-v2.lock`): an entry is written only while its history
// exists (the current file or a predecessor it is read through), so its
// directory exists too; a reader removes it only while that directory is
// gone, both under the lock. Under the lock each first reads the entry as it
// stands: naming never rewrites a newer version's entry, and removal takes only
// this version's entry for the path it read, so an entry named again or by a
// later revision since the reader read it stays. A tree that writes its history
// again at a path a reader saw missing keeps its entry. Revisions before this protocol name and
// remove entries in `<line>/histories/` without a lock, and never touch
// `histories-v2/`, so no entry here races an older revision. Until no such
// revision runs, a reader also borrows from that legacy register, strictly
// read-only: an entry whose directory has gone, or whose history the locked
// register already names, is skipped; the older revisions keep cleaning it.
// For the line's growth still to come, a key takes the tree's own peak first.
// When the tree has none, it takes the largest peak that any history the line
// names has measured for that key; a tree's first run is its largest. Only
// when no history has the key does the line count UNMEASURED_GROWTH of its
// charge. Nothing else reads a borrowed peak. A step's runaway bound, its CPU
// estimate and every history write read the tree's own history, so a peak
// another tree measured never sets a MemoryMax here. Where a forecast came
// from is said beside it: the started entry's `borrowed` and the start
// record's `forecast`.
//
// **Disk is not sized here.** A step's own temporary is admitted by statfs
// against its filesystem's floor (run.mjs, admission.ts). The disk peaks v6
// and v7 rows once carried are read and ignored, so no old row reaches
// scheduling and the next write drops them; so are the phase peaks older
// runners wrote.
import { createHash, randomUUID } from "node:crypto";
import { existsSync, mkdirSync, readdirSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { basename, dirname, join, resolve } from "node:path";
import { jobGrowth } from "./live-admission.ts";
import { fileURLToPath } from "node:url";

const nameOrder = (a: string, b: string): number => a < b ? -1 : a > b ? 1 : 0;
const measured = (value: unknown): value is number => typeof value === "number" && Number.isFinite(value) && value > 0;
const bytes = (value: unknown): value is number => Number.isSafeInteger(value) && (value as number) > 0;
const record = (value: unknown): value is Record<string, unknown> => Boolean(value) && typeof value === "object" && !Array.isArray(value);
const keys = (value: Record<string, unknown>, allowed: readonly string[]) => Object.keys(value).every(key => allowed.includes(key));
/** A step's name, and a job's key: lower-case words joined by hyphens. */
export const KEY = /^[a-z][a-z0-9-]*$/;
/** The tree these tools are in: the default root of every history. */
export const TOOLING_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "../..");

/** A removed step's checks, moved to the steps that now run them (owed.mjs). */
export type StepSuccessors = Readonly<Record<string, { readonly steps: readonly string[] }>>;

/** What a memory peak was measured over: a fixed step or one token of an elastic step. */
export type MemoryUnit = "step" | "token";
/**
 * A key's last few measured peaks, oldest first, in bytes per unit. A token
 * row keeps, for each peak, the tokens its step held at most (`tokens`, null
 * for a peak an older history kept without them).
 */
export type Peaks = { readonly unit: MemoryUnit; readonly peaks: readonly number[]; readonly tokens?: readonly (number | null)[] };
export type StepCosts = { readonly cpu?: number; readonly memory?: Peaks };
/** How older code sized a job; a row keeps it, and its samples are whole peaks either way. */
export type JobBasis = "job" | "worker";
/** Whole-job bytes, with the width an older sizing recorded beside them. */
export type JobSample = {readonly peak:number;readonly width:number};
export type JobPeaks = {readonly basis:JobBasis;readonly observations:readonly JobSample[]};
export type CostHistory = { readonly steps: ReadonlyMap<string, StepCosts>; readonly jobs: ReadonlyMap<string, JobPeaks>;
  readonly rustTests?:RustTestHistory;
  readonly rustTestCharges?: readonly RustTestCharge[];
  readonly rustTestArchiveSeeded?: true;
  readonly invalidHistory?: string;
  readonly unsupportedVersion?:FutureStateVersionError;readonly legacyJobs?:readonly string[];readonly legacyFile?:string };
export const COST_HISTORY_VERSION=10;
export const COST_HISTORY_NAME="steps-v10.json";
/** The namespaces a new history imports while it is absent, newest first. */
const PREDECESSORS=["steps-v9.json","steps-v8.json","steps-v7.json","steps-v6.json","steps-v5.json","steps.json"];
const predecessor=(file:string)=>{
  if(basename(file)!==COST_HISTORY_NAME||existsSync(file))return file;
  return PREDECESSORS.map(name=>join(dirname(file),name)).find(existsSync)??file;
};

/** Peaks kept per key: one small run among them does not shrink its measured peak. */
export const KEPT_PEAKS = 5;

const empty = (): CostHistory => ({ steps: new Map(), jobs: new Map() });

export type RustTestSample = {name:string;cpu:number;peak:number};
export type RustTestObservation = {units:readonly RustTestSample[];width?:{planned:number;achieved:number}};
/** Whole-step charge in the same units as live admission. A miss can be
 * retained from a completed failure, whose work cannot train a forecast. */
export type RustTestCharge = {
  readonly run: string;
  readonly targets: readonly string[];
  readonly width: number;
  readonly peak: number;
  readonly forecast: number | null;
  readonly train: boolean;
};
const RUST_TEST_CHARGE_SAMPLES = 20;
type TestUnitCost = {cpu:readonly number[];peaks:readonly number[]};
type RustTestHistory = {units:ReadonlyMap<string,TestUnitCost>;widths:ReadonlyMap<number,number>};

const testUnitName=(name:string)=>name===RUST_TEST_COMMON||name===RUST_TEST_NATIVE||/^[^/\s][^\s]*\.rs$/.test(name);
const cpuCost=(value:unknown):value is number=>typeof value==='number'&&Number.isFinite(value)&&value>=0;
const validReplayWidth=(planned:unknown,achieved:unknown)=>bytes(planned)&&bytes(achieved)&&(achieved as number)<=(planned as number);

export function rustTestCharge(value: unknown): value is RustTestCharge {
  return record(value) && keys(value, ["run", "targets", "width", "peak", "forecast", "train"]) &&
    typeof value.run === "string" && value.run.length > 0 &&
    Array.isArray(value.targets) && value.targets.every((name, index, targets) =>
      typeof name === "string" && testUnitName(name) && name !== RUST_TEST_COMMON && name !== RUST_TEST_NATIVE &&
      !name.split("/").some(part => part === "" || part === "." || part === "..") &&
      (index === 0 || targets[index - 1] < name)) &&
    Number.isSafeInteger(value.width) && (value.width as number) >= 0 && (value.width as number) <= value.targets.length &&
    ((value.width === 0) === (value.targets.length === 0)) &&
    bytes(value.peak) && (value.forecast === null || bytes(value.forecast)) && typeof value.train === "boolean";
}

function parseRustTestHistory(value:unknown):RustTestHistory|null {
  if(!record(value)||!keys(value,['units','widths'])||!record(value.units)||!record(value.widths))return null;
  const units=new Map<string,TestUnitCost>(),widths=new Map<number,number>();
  for(const [name,row] of Object.entries(value.units)){
    if(!testUnitName(name)||!record(row)||!keys(row,['cpu','peaks'])||!Array.isArray(row.cpu)||!Array.isArray(row.peaks)||
      !row.peaks.length||row.peaks.length>KEPT_PEAKS||row.peaks.length!==row.cpu.length||!row.cpu.every(cpuCost)||!row.peaks.every(bytes))return null;
    units.set(name,{cpu:row.cpu,peaks:row.peaks});
  }
  for(const [key,width] of Object.entries(value.widths)){
    const planned=Number(key);
    if(String(planned)!==key||!validReplayWidth(planned,width))return null;
    widths.set(planned,width as number);
  }
  return {units,widths};
}

/** A row's peaks; from v10, a token row's tokens beside them, one per peak, null where an older history kept none. */
function parsePeaks(value: unknown, units: readonly MemoryUnit[], withTokens: boolean): Peaks | null {
  if (!record(value) || !keys(value, withTokens && value.unit === "token" ? ["unit", "peaks", "tokens"] : ["unit", "peaks"]) || !units.includes(value.unit as MemoryUnit)) return null;
  const peaks = value.peaks, tokens = value.tokens;
  if (!Array.isArray(peaks) || peaks.length === 0 || peaks.length > KEPT_PEAKS || !peaks.every(bytes)) return null;
  if (tokens === undefined) return { unit: value.unit as MemoryUnit, peaks };
  if (!Array.isArray(tokens) || tokens.length !== peaks.length || !tokens.every(count => count === null || bytes(count))) return null;
  return { unit: value.unit as MemoryUnit, peaks, tokens };
}

/** Whether an older runner's phase peaks are well formed; they are read past. */
function validPhases(value: unknown): boolean {
  return record(value) && Object.keys(value).length > 0 && Object.entries(value).every(([name, peaks]) =>
    KEY.test(name) && Array.isArray(peaks) && peaks.length > 0 && peaks.length <= KEPT_PEAKS && peaks.every(bytes));
}

/** A supported view, with old step observations retained. The versioned
 * namespace imports its predecessor only before its first publication;
 * older historical candidates continue writing their own file. */
export function readCostHistory(file: string,report:(line:string)=>void=console.error): CostHistory {
  const input=predecessor(file);
  const versioned = basename(input) === COST_HISTORY_NAME || basename(input) === "steps-v9.json" || basename(input) === "steps-v8.json";
  const invalid = () => {
    const invalidHistory = "invalid scheduling history in " + input;
    report(invalidHistory);
    return { ...empty(), invalidHistory };
  };
  let value: unknown;
  try { value = JSON.parse(readFileSync(input, "utf8")); }
  catch (error) {
    return versioned && (error as NodeJS.ErrnoException).code !== "ENOENT" ? invalid() : empty();
  }
  const unsupportedVersion=futureStateVersion(value,COST_HISTORY_VERSION,input);
  if(unsupportedVersion){report(unsupportedVersion.message);return {...empty(),unsupportedVersion};}
  if (!record(value)) return versioned ? invalid() : empty();
  if (value.version === 2 && !versioned) return empty(); // Legacy wait4 CPU cannot seed cgroup CPU history.
  const bad = versioned || value.version === 8 || value.version === 9 || value.version === 10 ? invalid : empty;
  const fields = ["version", "cpu_measure", "steps", "jobs"];
  if (value.version === 8 || value.version === 9 || value.version === 10) fields.push("rustTests");
  if (value.version === 9 || value.version === 10) fields.push("rustTestCharges", "rustTestArchiveSeeded");
  if ((value.version!==3&&value.version!==4&&value.version!==5&&value.version!==6&&value.version!==7&&value.version!==8&&value.version!==9&&value.version!==10) ||
    !keys(value,fields) || !record(value.steps) || !record(value.jobs)) return bad();
  const steps = new Map<string, StepCosts>(), jobs = new Map<string, JobPeaks>();
  for (const [name, row] of Object.entries(value.steps)) {
    if (name==='tests'||value.version<8&&hasLegacyAggregate(name)) continue;
    const fields = value.version>=7 ? ["cpu", "memory", "disk", "phases"] :
      value.version===6 ? ["cpu", "memory", "disk"] : ["cpu", "memory"];
    if (!KEY.test(name) || !record(row) || !keys(row, fields)) return bad();
    if (row.cpu !== undefined && !measured(row.cpu)) return bad();
    const memory = row.memory === undefined ? undefined : parsePeaks(row.memory, ["step", "token"], value.version >= 10);
    // An old row's disk and phase peaks are read past: disk is admitted by statfs, and nothing is sized by phase.
    if (memory === null || (row.phases !== undefined && !validPhases(row.phases)) ||
      (row.cpu === undefined && memory === undefined && row.disk === undefined && row.phases === undefined)) return bad();
    const cpu=value.version!==3&&value.cpu_measure===STEP_CPU_MEASURE?row.cpu:undefined;
    if(cpu!==undefined||memory)steps.set(name,{...(cpu!==undefined?{cpu:cpu as number}:{}),...(memory?{memory}:{})});
  }
  // v6 added step disk peaks to v5's rows; their jobs share one meaning.
  if(value.version<5){
    const legacyJobs=Object.keys(value.jobs).sort();
    if(legacyJobs.length)report(`memory history: ignoring ${legacyJobs.length} ambiguous legacy job key(s) in ${input}; sizing basis and measured width are absent: ${legacyJobs.join(", ")}`);
    return {steps,jobs,legacyJobs,legacyFile:input};
  }
  for (const [key, row] of Object.entries(value.jobs)) {
    if(!KEY.test(key)||!record(row)||!keys(row,["basis","observations"])||(row.basis!=="job"&&row.basis!=="worker")||!Array.isArray(row.observations)||row.observations.length>KEPT_PEAKS)return bad();
    const basis=row.basis,observations:JobSample[]=[];
    for(const sample of row.observations){
      if(!record(sample)||!keys(sample,["peak","width"])||!bytes(sample.peak)||!bytes(sample.width)||(basis==="job"&&sample.width!==1))return bad();
      observations.push({peak:sample.peak as number,width:sample.width as number});
    }
    jobs.set(key,{basis,observations});
  }
  const rustTests=value.rustTests===undefined?undefined:parseRustTestHistory(value.rustTests);
  if(rustTests===null)return bad();
  const charges = value.rustTestCharges;
  if (charges !== undefined &&
      (!Array.isArray(charges) || charges.length > RUST_TEST_CHARGE_SAMPLES || !charges.every(rustTestCharge))) return bad();
  const seeded = value.rustTestArchiveSeeded;
  if (seeded !== undefined && seeded !== true) return bad();
  return { steps, jobs, rustTests, rustTestCharges: charges, rustTestArchiveSeeded: seeded };
}

/** The CPU seconds each step's checks took when they last passed. */
export function stepCpu(history: CostHistory): ReadonlyMap<string, number> {
  return new Map([...history.steps].flatMap(([name, row]) => row.cpu === undefined ? [] : [[name, row.cpu] as [string, number]]));
}

/** Bootstrap from the runner's last completed summary when this cache did
 * not yet exist. A later run of a few steps must not erase timings already retained. */
export function readPreviousStepCpu(file: string): ReadonlyMap<string, number> {
  try {
    const row = JSON.parse(readFileSync(file, "utf8")) as {
      schema?: number; environment?: { canonical?: boolean }; steps?: { name: string; verdict: string; cpu?: number;cpu_measure?:string }[];
    };
    if (row.schema !== 1 || row.environment?.canonical !== true || !Array.isArray(row.steps)) return new Map();
    const seen = new Set<string>(), result = new Map<string, number>();
    for (const step of row.steps) {
      if (!step || typeof step.name !== "string" || !KEY.test(step.name) || seen.has(step.name)) return new Map();
      seen.add(step.name);
      if (!hasLegacyAggregate(step.name) && step.verdict === "PASS" && measured(currentStepCpu(step))) result.set(step.name,step.cpu!);
    }
    return result;
  } catch { return new Map(); }
}

/**
 * A successor's share of its predecessor's measured work, for the successors
 * that have none of their own yet. The predecessor's total is conserved: it is
 * split by the successors' baseline CPU when every one of them has a baseline,
 * and equally otherwise. Giving each successor the whole total would multiply
 * the work a split step is estimated to bring. A retired check (no successors)
 * passes its work to nobody.
 *
 * **A successor named by two measured predecessors inherits nothing.** Two
 * removed steps may be distinct checks merged into one (their work adds) or
 * one check renamed twice (it does not), and the table does not say which; the
 * successor's baseline is the estimate until its own run is measured.
 */
export function inheritedStepWork(history: ReadonlyMap<string, number>, baseline: (name: string) => number | undefined,
  successors: StepSuccessors): ReadonlyMap<string, number> {
  const shares = new Map<string, number>(), ambiguous = new Set<string>();
  for (const [predecessor, { steps }] of Object.entries(successors)) {
    const total = history.get(predecessor);
    if (!measured(total) || steps.length === 0) continue;
    const weights = steps.map(baseline);
    const proportional = weights.every(measured);
    const sum = proportional ? weights.reduce((a, b) => a + (b as number), 0) : steps.length;
    steps.forEach((step, i) => {
      if (measured(history.get(step))) return;
      if (shares.has(step)) ambiguous.add(step);
      shares.set(step, total * (proportional ? (weights[i] as number) : 1) / sum);
    });
  }
  for (const step of ambiguous) shares.delete(step);
  return shares;
}

/** The slots a step can use at once: its own width, the run's slots, and the
 * run's frontends when its workers start frontends. */
export function usableWidth(step: { readonly slots?: number; readonly fe?: boolean }, budget: { readonly slots: number; readonly frontends: number }): number {
  return Math.max(1, Math.min(step.slots ?? 1, budget.slots, step.fe ? budget.frontends : Infinity));
}

/** Start the longest uncontended steps first. Equal and absent estimates use
 * the same name ordering on every Node. */
export function orderStepStarts(names: readonly string[], seconds: (name: string) => number): string[] {
  const estimate = (name: string): number => { const value = seconds(name); return measured(value) ? value : 0; };
  return [...names].sort((a, b) => estimate(b) - estimate(a) || nameOrder(a, b));
}

// ---------------------------------------------------------------------------
// Measured peaks.
// ---------------------------------------------------------------------------

/** What a key's last few measured peaks say it holds at most: the largest of them. */
export const measuredPeak = (peaks: readonly number[]): number => Math.max(...peaks);

/** One unit of a step's measured peak (the step, or one token), on its own unit; undefined when never measured on it. */
export function stepPeak(history: CostHistory, step: string, unit: MemoryUnit): number | undefined {
  const own = history.steps.get(step)?.memory;
  return own && own.unit === unit ? measuredPeak(own.peaks) : undefined;
}

/** How a step is measured and sized: a fixed step whole, an elastic step per token at the tokens it can hold at once (`usableWidth`). */
export type StepShape = { readonly unit: "step" } | { readonly unit: "token"; readonly width: number };

/**
 * A step's whole forecast peak, as admission and its runaway bound read it;
 * undefined when never measured on its unit. A fixed step's is its measured
 * peak. An elastic step's, when any kept run held its full `width` of tokens
 * at its memory peak, is the largest whole peak its kept runs held (per-token
 * peak times the tokens held at that peak); a peak an older history kept
 * without its tokens is no evidence then. Without such a run, its largest
 * per-token peak times the width.
 */
export function stepForecast(history: CostHistory, step: string, shape: StepShape): number | undefined {
  const own = history.steps.get(step)?.memory;
  if (!own || own.unit !== shape.unit) return undefined;
  if (shape.unit === "step") return measuredPeak(own.peaks);
  const { width } = shape, tokens = own.tokens ?? own.peaks.map(() => null);
  if (!tokens.some(count => count !== null && count >= width)) return measuredPeak(own.peaks) * width;
  return Math.max(...own.peaks.flatMap((peak, index) => { const held = tokens[index]; return held === null || held === undefined ? [] : [peak * held]; }));
}

/** A block: the least runaway bound a measured step gets. */
const RUNAWAY_BLOCK = 2 ** 30;
/** How many times its forecast a step's runaway bound is: a tool sizing its
 * workers by NTS_GATE_STEP_MEMORY_BYTES keeps within the forecast at this
 * fraction of it (rust-input-coverage-pool.ts). */
export const RUNAWAY_FACTOR = 2;

/**
 * A step's runaway MemoryMax, in whole pages, of the `capacityBytes` the
 * machine could ever give a run: twice its forecast (`stepForecast`), at
 * least a block; a step never measured is bounded by `unmeasuredLimit`.
 */
export function runawayBound(forecast: number | undefined, capacityBytes: number): number {
  const pages = (bytes: number) => Math.ceil(bytes / 4096) * 4096;
  return Math.min(pages(capacityBytes), forecast === undefined ? pages(unmeasuredLimit(capacityBytes)) : Math.max(RUNAWAY_BLOCK, pages(RUNAWAY_FACTOR * forecast)));
}

/**
 * Whether a job peak can have been held on a machine of `machineBytes`
 * (its MemTotal). One above it is impossible: no job of the key held it. Such
 * rows were recorded forecasts (a nested demand recorded as its parent's
 * peak, before #1802), and a process tree's summed charge can count shared
 * pages twice. A record refuses one (`recordJobPeak`) and a forecast ignores
 * it (`AdmissionPeaks.job`); `admit.ts --status` names each still kept.
 */
export const possibleJobPeak = (peak: number, machineBytes: number): boolean => peak <= machineBytes;

/**
 * A job key's measured peak on a machine of `machineBytes`: the largest whole
 * peak its last few runs held, among those such a machine can hold
 * (`possibleJobPeak`); undefined when never measured there.
 */
export function jobPeak(history: CostHistory, key: string, machineBytes: number): number | undefined {
  const peaks = (history.jobs.get(key)?.observations ?? []).map(row => row.peak).filter(peak => possibleJobPeak(peak, machineBytes));
  return peaks.length ? measuredPeak(peaks) : undefined;
}

/** A kept job peak no run on this machine can have held (`possibleJobPeak`). */
export type ImpossiblePeak = { readonly history: string; readonly key: string; readonly peak: number };

/** Every job peak of `histories` above `machineBytes`, by history, key and peak. */
export function impossiblePeaks(histories: readonly SharedHistory[], machineBytes: number): ImpossiblePeak[] {
  return histories.flatMap(({ file, history }) => [...history.jobs].flatMap(([key, row]) =>
    row.observations.filter(({ peak }) => !possibleJobPeak(peak, machineBytes)).map(({ peak }) => ({ history: file, key, peak }))));
}

/**
 * A gate run's growth still to come, for the line's register (live-admission.ts's
 * `toCome`): of each running part, its measured peak less its charge, or for a
 * part never measured UNMEASURED_GROWTH of its charge (`jobGrowth`). A part
 * that holds more than its measured peak has refuted it, and counts as never
 * measured.
 */
export function partsToCome(parts: Iterable<{ readonly peak: number | undefined; readonly charge: number }>): number {
  let toCome = 0;
  for (const { peak, charge } of parts) toCome += jobGrowth({ peakBytes: peak ?? null, toCome: null }, charge);
  return toCome;
}

/**
 * A gate run's growth still to come (`partsToCome`) with each named step's
 * part of it above zero (live-admission.ts's `parts`), so its entry can say
 * which step a wait behind it waits for. The parts sum to `toCome`.
 */
export function stepsGrowth(steps: Iterable<{ readonly name: string; readonly peak: number | undefined; readonly charge: number }>): { toCome: number; parts: Record<string, number> } {
  let toCome = 0;
  const parts: Record<string, number> = {};
  for (const { name, peak, charge } of steps) {
    const bytes = jobGrowth({ peakBytes: peak ?? null, toCome: null }, charge);
    toCome += bytes;
    if (bytes > 0) parts[name] = (parts[name] ?? 0) + bytes;
  }
  return { toCome, parts };
}

/**
 * The Rust test step's measured work and peak from its units: the shared
 * fixed units and exactly the selected replays, `grants` of them at once.
 * Its peak is the largest of the common stage, the native stage and the
 * largest replays that run together; undefined while any is unmeasured.
 */
export function rustTestForecast(history:CostHistory,targets:readonly string[],grants:number){
  const saved=history.rustTests;
  const width=Math.min(grants,targets.length);
  const unit=(name:string)=>{
    const sample=saved?.units.get(name);
    return {name,cpu:sample?Math.max(...sample.cpu):null,peak:sample?measuredPeak(sample.peaks):undefined};
  };
  const common=unit(RUST_TEST_COMMON),native=unit(RUST_TEST_NATIVE);
  const binaries=targets.map(unit);
  const units=[common,...binaries,native];
  const missing=units.filter(row=>row.cpu===null).map(row=>row.name);
  const cpu=units.reduce((total,row)=>total+(row.cpu??0),0);
  const unmeasured=units.some(row=>row.peak===undefined);
  const replay=binaries.map(row=>row.peak??0).sort((a,b)=>b-a).slice(0,width).reduce((sum,bytes)=>sum+bytes,0);
  return {cpu,missing,units,width,peak:unmeasured?undefined:Math.max(common.peak!,replay,native.peak!)};
}

function compatibleTestPeak(cohort: readonly RustTestCharge[], targets: readonly string[], width: number): number | undefined {
  const compatible = cohort.filter(row => row.train && row.width === width &&
    targets.every(target => row.targets.includes(target)));
  const exact = compatible.filter(row => row.targets.length === targets.length);
  const matches = exact.length ? exact : compatible;
  return matches.length ? measuredPeak(matches.slice(-KEPT_PEAKS).map(row => row.peak)) : undefined;
}

/** Reforecast each observed workload from earlier completed rows, then round
 * the largest positive residual up to a binary byte boundary. Cold forecasts
 * have no comparable residual. */
export function rustTestChargePad(cohort: readonly RustTestCharge[]): number {
  let worst = 0;
  for (const [index, row] of cohort.entries()) {
    if (!row.train) continue;
    const previous = compatibleTestPeak(cohort.slice(0, index), row.targets, row.width);
    if (previous !== undefined) worst = Math.max(worst, row.peak - previous);
  }
  return worst ? 2 ** Math.ceil(Math.log2(worst)) : 0;
}

/** Only live admission uses joint charge. CPU allowances and cgroup runaway
 * limits continue to use the independently measured unit history. */
export function rustTestAdmissionPeak(history: CostHistory, targets: readonly string[],
  units: ReturnType<typeof rustTestForecast>): number | undefined {
  const cohort = history.rustTestCharges ?? [];
  const joint = compatibleTestPeak(cohort, targets, units.width);
  if (joint === undefined) return units.peak;
  const phaseFloor = units.units.filter(unit => unit.name === RUST_TEST_COMMON || unit.name === RUST_TEST_NATIVE);
  return Math.max(joint + rustTestChargePad(cohort), ...phaseFloor.map(unit => unit.peak ?? 0));
}

/**
 * The runaway cap of a step never measured, of the `capacityBytes` the
 * machine could ever give a run: half, as wide as the widest step. A step is
 * measured on its first run; a cap as large as the machine would let one
 * runaway take everything.
 */
export function unmeasuredLimit(capacityBytes: number): number {
  return Math.floor(capacityBytes / 2);
}

// ---------------------------------------------------------------------------
// The machine's histories (see "Admission falls back to the machine's histories").
// ---------------------------------------------------------------------------

/** The line's register of the histories on its machine: one file per history, naming it, under the register's lock. */
export const HISTORIES_DIR = "histories-v2";
/** The register of revisions before the lock: read, never written or removed here (see the header). */
export const LEGACY_HISTORIES_DIR = "histories";
const HISTORY_ENTRY_VERSION = 1;
const entryIn = (folder: string, path: string) =>
  join(folder, `${createHash("sha256").update(path).digest("hex").slice(0, 32)}.json`);
const registerEntry = (line: string, path: string) => entryIn(join(line, HISTORIES_DIR), path);
/** The lock that orders naming and removal in `line`'s register: `<line>/histories-v2.lock`. */
export const registerLock = (line: string): string => `${join(line, HISTORIES_DIR)}.lock`;

/**
 * Names history `file` in `line`'s register, so admission in another tree can
 * forecast from what it measured. It is named while it exists: the current
 * file, or a predecessor (`steps-v9.json`) it is read through. A history not
 * written yet is not named, even when its directory exists (a cold full-check
 * target's launcher makes it first), and the write that makes it names it.
 * Naming one history again changes nothing. An
 * entry is renamed whole into place, so a reader sees no entry or the whole
 * one, never a part. It is named under the register's lock, which waits a
 * bounded time. Returns a warning when the history could not be named;
 * nothing else changes, and nothing is thrown into the caller's job.
 */
export function shareHistory(line: string, file: string): string | undefined {
  const path = resolve(file), entry = registerEntry(line, path);
  const text = JSON.stringify({ version: HISTORY_ENTRY_VERSION, path }) + "\n";
  try {
    mkdirSync(dirname(entry), { recursive: true });
    const lock = lockFileSync(registerLock(line), registerLock(line), fileLockDeadline(), true);
    if (!lock) return `${registerLock(line)} stayed locked for ${LOCK_WAIT_SECONDS} s`;
    try {
      // An entry is written only while its history exists, so its directory does: a reader removes it only while that directory is gone.
      if (!existsSync(predecessor(path))) return undefined;
      const present = entryOnDisk(entry);
      // Equal: named already. Newer: a later revision's entry, which this one never rewrites.
      if (present?.text === text || (present?.version ?? 0) > HISTORY_ENTRY_VERSION) return undefined;
      const pending = `${entry}.${process.pid}.${randomUUID()}.tmp`;
      try { writeFileSync(pending, text, { flag: "wx" }); renameSync(pending, entry); }
      finally { rmSync(pending, { force: true }); }
      return undefined;
    } finally { lock.release(); }
  } catch (error) { return `${path} is not named in ${join(line, HISTORIES_DIR)}: ${error instanceof Error ? error.message : String(error)}`; }
}

/**
 * Entry file `entry` as it stands now: its text, and its version and path
 * when it parses as an entry of some version; undefined when there is none.
 * Read under the register's lock, it is what naming and removal may change.
 */
function entryOnDisk(entry: string): { text: string; version?: number; path?: unknown } | undefined {
  let text: string;
  try { text = readFileSync(entry, "utf8"); }
  catch (error) { if ((error as NodeJS.ErrnoException).code === "ENOENT") return undefined; throw error; }
  try {
    const value: unknown = JSON.parse(text);
    if (record(value) && typeof value.version === "number") return { text, version: value.version, path: value.path };
  } catch { /* malformed: its history's writer replaces it */ }
  return { text };
}

/**
 * Removes `entry`, which named `path`, when under the register's lock it
 * still is this version's entry naming `path` and that history's directory is
 * still gone. Another version's entry, or one named again since the reader
 * read it, is kept. The lock is tried once, never waited for: held, or not to
 * be had, the entry is kept for a later reader.
 */
function dropRemoved(line: string, entry: string, path: string): void {
  let lock: { release(): void } | null;
  try { lock = lockFileSync(registerLock(line), registerLock(line), fileLockDeadline(), false); }
  catch { return; }
  if (!lock) return;
  try {
    const present = entryOnDisk(entry);
    if (present?.version === HISTORY_ENTRY_VERSION && present.path === path && !existsSync(dirname(path))) rmSync(entry, { force: true });
  }
  catch { /* kept: a later reader tries again */ }
  finally { lock.release(); }
}

/** A history the line's register names, as read now. */
export type SharedHistory = { readonly file: string; readonly history: CostHistory };

/**
 * The histories `line`'s registers name, other than `own`, each read now. An
 * entry of the locked register whose history's directory has gone (its tree
 * was removed) is dropped when it is still gone under the register's lock
 * (`dropRemoved`). The legacy register is only read: an entry of it whose
 * directory has gone, or whose history the locked register names, is skipped.
 * One that cannot be read as a history (another version's entry or history)
 * is skipped and kept.
 */
export function sharedHistories(line: string, own?: string): SharedHistory[] {
  const mine = own === undefined ? undefined : resolve(own), shared: SharedHistory[] = [], named = new Set<string>();
  const read = (path: string) => {
    if (path === mine) return;
    const history = readCostHistory(path, () => {});
    if (history.invalidHistory === undefined && history.unsupportedVersion === undefined) shared.push({ file: path, history });
  };
  for (const { entry, path } of registerEntries(join(line, HISTORIES_DIR))) {
    if (!existsSync(dirname(path))) { dropRemoved(line, entry, path); continue; }
    named.add(path);
    read(path);
  }
  for (const { path } of registerEntries(join(line, LEGACY_HISTORIES_DIR))) {
    if (named.has(path) || !existsSync(dirname(path))) continue;
    read(path);
  }
  return shared;
}

/** The entries in register `folder` that name a history, in name order. */
function registerEntries(folder: string): { entry: string; path: string }[] {
  let names: string[];
  try { names = readdirSync(folder); }
  catch (error) { if ((error as NodeJS.ErrnoException).code === "ENOENT") return []; throw error; }
  const entries: { entry: string; path: string }[] = [];
  for (const name of names.filter(name => name.endsWith(".json")).sort(nameOrder)) {
    const entry = join(folder, name);
    let path: unknown;
    try {
      const value: unknown = JSON.parse(readFileSync(entry, "utf8"));
      if (record(value) && value.version === HISTORY_ENTRY_VERSION) path = value.path;
    } catch { continue; /* gone since the listing */ }
    if (typeof path === "string" && resolve(path) === path && entryIn(folder, path) === entry) entries.push({ entry, path });
  }
  return entries;
}

/** A peak admission forecasts from, with the other trees' histories it was borrowed from: none when it is the tree's own. */
export type AdmissionPeak = { readonly peak: number; readonly borrowed: readonly string[] };

/** What the line's growth still to come is forecast from: the tree's own peaks, else the machine's largest. */
export type AdmissionPeaks = {
  /** A step's whole forecast peak in its shape (see `stepForecast`). */
  step(name: string, shape: StepShape): AdmissionPeak | undefined;
  /** A job key's whole peak on a machine of `machineBytes` (`jobPeak`). */
  job(key: string, machineBytes: number): AdmissionPeak | undefined;
  /** The tree's history with each Rust test unit it never measured taken from the machine's largest, for `rustTestForecast`. */
  readonly rustTests: CostHistory;
  /** The histories the Rust test units of `targets` were borrowed from. */
  rustTestsBorrowed(targets: readonly string[]): string[];
};

/**
 * Admission's view of `own` and the machine's `shared` histories: a key the
 * tree has measured is its own, a key it never measured takes the largest
 * peak any shared history holds for it, and a key no history holds has none.
 */
export function admissionPeaks(own: CostHistory, shared: readonly SharedHistory[]): AdmissionPeaks {
  const either = (read: (history: CostHistory) => number | undefined): AdmissionPeak | undefined => {
    const mine = read(own);
    if (mine !== undefined) return { peak: mine, borrowed: [] };
    let best: { peak: number; file: string } | undefined;
    for (const { file, history } of shared) {
      const peak = read(history);
      if (peak !== undefined && (best === undefined || peak > best.peak)) best = { peak, file };
    }
    return best && { peak: best.peak, borrowed: [best.file] };
  };
  const owned = own.rustTests?.units ?? new Map<string, TestUnitCost>();
  const units = new Map(owned), borrowedUnits = new Map<string, string>();
  for (const { file, history } of shared) {
    for (const [name, row] of history.rustTests?.units ?? []) {
      if (owned.has(name)) continue;
      const kept = units.get(name);
      if (kept === undefined || measuredPeak(row.peaks) > measuredPeak(kept.peaks)) { units.set(name, row); borrowedUnits.set(name, file); }
    }
  }
  const rustTests: CostHistory = borrowedUnits.size ? { ...own, rustTests: { units, widths: own.rustTests?.widths ?? new Map() } } : own;
  return {
    step: (name, shape) => either(history => stepForecast(history, name, shape)),
    job: (key, machineBytes) => either(history => jobPeak(history, key, machineBytes)),
    rustTests,
    rustTestsBorrowed: targets => [...new Set([RUST_TEST_COMMON, ...targets, RUST_TEST_NATIVE].flatMap(name => borrowedUnits.get(name) ?? []))].sort(nameOrder),
  };
}

/** Admission's view of the tree's history in `file` and the histories `line` names. */
export const machinePeaks = (file: string, own: CostHistory, line: string): AdmissionPeaks => admissionPeaks(own, sharedHistories(line, file));

// ---------------------------------------------------------------------------
// The file.
// ---------------------------------------------------------------------------

/**
 * The history of the target a tool runs against: NTS_GATE_COSTS_DIR's, as
 * the gate gives each step and a test names its own; else CARGO_TARGET_DIR's,
 * else the tooling tree's `target`.
 */
export function historyFile(env: NodeJS.ProcessEnv = process.env, root: string = TOOLING_ROOT): string {
  const target = env.CARGO_TARGET_DIR ? resolve(env.CARGO_TARGET_DIR) : join(root, "target");
  return join(resolve(env.NTS_GATE_COSTS_DIR ?? join(target, "gate-costs")), COST_HISTORY_NAME);
}

/** An observed run starts with the tree's measured sizing, but writes only
 * its own history. The snapshot uses the ordinary writer's lock and keeps
 * its exact bytes (including an unsupported version's refusal). */
export function snapshotCostHistory(source:string,destination:string):void{
  if(resolve(source)===resolve(destination))throw Error('observation history must be separate from ordinary history');
  if(!existsSync(dirname(source)))return;
  const unlock=lockHistory(source);
  if(!unlock)throw Error(`${source} stayed locked for ${LOCK_WAIT_SECONDS} s while snapshotting observation history`);
  const pending=`${destination}.${process.pid}.${randomUUID()}`;
  try{
    const input=predecessor(source);
    let bytes:Buffer;try{bytes=readFileSync(input);}catch(error){if((error as NodeJS.ErrnoException).code==='ENOENT')return;throw error;}
    if(existsSync(destination))throw Error('observation history already exists: '+destination);
    mkdirSync(dirname(destination),{recursive:true});
    writeFileSync(pending,bytes,{flag:'wx',mode:0o600});renameSync(pending,destination);
  }finally{try{rmSync(pending,{force:true});}finally{unlock();}}
}

/** A step's memory high-water mark, with the tokens it held when that sample was taken. */
export type PeakSample = { readonly bytes: number; readonly tokens: number };

/**
 * The high-water mark after a sample of `bytes` while the step held `tokens`.
 * A token pool grants and releases tokens throughout an elastic step, so the
 * most it held and the most tokens it held can fall at different times: the
 * mark keeps the tokens of its own sample. A sample no higher keeps the mark.
 */
export function nextPeakSample(mark: PeakSample | undefined, bytes: number, tokens: number): PeakSample {
  return mark !== undefined && mark.bytes >= bytes ? mark : { bytes, tokens };
}

/** An elastic step's history row from its high-water mark: per token of the tokens held at that sample, at least one. */
export function tokenPeakObservation(mark: PeakSample): { unit: "token"; peak: number; tokens: number } {
  const tokens = Math.max(1, mark.tokens);
  return { unit: "token", peak: Math.ceil(mark.bytes / tokens), tokens };
}

export type StepObservation = {
  name: string; verdict?: string; cpu?: number;cpu_measure?:string;
  /** The most it held, per unit, and for a token row the tokens it held at that peak: present only for a step that ran to its own end. */
  memory?: { unit: "step" | "token"; peak: number; tokens?: number };
};
/** A job's whole peak, from one run. */
export type JobObservation = {key:string;peak:number};

/** A row with `peak` joined to its last few; a token row keeps the tokens beside each, null where they are not known. */
function appended(kept: Peaks | undefined, unit: MemoryUnit, peak: number, tokens: number | undefined): Peaks {
  const same = kept?.unit === unit ? kept : undefined, peaks = [...(same?.peaks ?? []), peak].slice(-KEPT_PEAKS);
  if (unit !== "token") return { unit, peaks };
  return { unit, peaks, tokens: [...(same?.tokens ?? same?.peaks.map(() => null) ?? []), bytes(tokens) ? tokens : null].slice(-KEPT_PEAKS) };
}

/**
 * Adds what a run or a job measured to the history in `file`, under its lock,
 * and publishes the merged history atomically: a passing step's CPU seconds
 * replace its last, a peak joins its key's last few. `initialCpu` seeds CPU
 * seconds the file does not hold yet. The history's directory is made only
 * where its parent exists: a target, or a test's own directory that has not
 * been removed. A failure is observation-only, returned as a warning.
 */
export function writeCostHistory(file: string, observed: {
  steps?: Iterable<StepObservation>; jobs?: Iterable<JobObservation>; rustTests?: RustTestObservation;
  rustTestCharge?: RustTestCharge; seedRustTestCharges?: readonly RustTestCharge[];
},
  initialCpu: ReadonlyMap<string, number> = new Map()): string | undefined {
  let unlock: (() => void) | null = null;
  try {
    try { mkdirSync(dirname(file)); } catch (error) { if ((error as NodeJS.ErrnoException).code !== "EEXIST") throw error; }
    unlock = lockHistory(file);
    if (unlock === null) return `${file} stayed locked for ${LOCK_WAIT_SECONDS} s`;
    const current = readCostHistory(file,()=>{});
    if(current.unsupportedVersion)return current.unsupportedVersion.message;
    if(current.invalidHistory)return current.invalidHistory;
    const steps = new Map<string, StepCosts>();
    for (const [name, cpu] of initialCpu) if (name!=='tests'&&KEY.test(name) && measured(cpu)) steps.set(name, { cpu });
    for (const [name, row] of current.steps) steps.set(name, { ...steps.get(name), ...row });
    const jobs = new Map(current.jobs);
    for (const row of observed.steps ?? []) {
      if (row.name==='tests'||!KEY.test(row.name)) continue;
      const was = steps.get(row.name) ?? {};
      const cpu = row.verdict === "PASS" && measured(currentStepCpu(row)) ? row.cpu : was.cpu;
      const memory = row.memory && bytes(row.memory.peak) ? appended(was.memory, row.memory.unit, row.memory.peak, row.memory.tokens) : was.memory;
      if (cpu !== undefined || memory !== undefined) steps.set(row.name, { ...(cpu !== undefined ? { cpu } : {}), ...(memory ? { memory } : {}) });
    }
    for (const row of observed.jobs ?? []) {
      if(!KEY.test(row.key)||!bytes(row.peak))throw new Error("invalid memory observation for job "+row.key);
      // A row an older sizing bound keeps its basis; every sample is a whole peak.
      const was=jobs.get(row.key);
      jobs.set(row.key,{basis:was?.basis??"job",observations:[...(was?.observations??[]),{peak:row.peak,width:1}].slice(-KEPT_PEAKS)});
    }
    let rustTests=current.rustTests;
    if(observed.rustTests){
      const units=new Map(rustTests?.units),widths=new Map(rustTests?.widths);
      for(const {name,cpu,peak} of observed.rustTests.units){
        if(!testUnitName(name)||!cpuCost(cpu)||!bytes(peak))throw Error('invalid Rust test unit observation: '+name);
        const previous=units.get(name);
        units.set(name,{cpu:[...(previous?.cpu??[]),cpu].slice(-KEPT_PEAKS),peaks:[...(previous?.peaks??[]),peak].slice(-KEPT_PEAKS)});
      }
      const width=observed.rustTests.width;
      if(width){
        if(!validReplayWidth(width.planned,width.achieved))throw Error('invalid Rust test replay width');
        widths.set(width.planned,width.achieved);
      }
      rustTests={units,widths};
    }
    let rustTestCharges = current.rustTestCharges;
    let rustTestArchiveSeeded = current.rustTestArchiveSeeded;
    if (!rustTestArchiveSeeded && observed.seedRustTestCharges) {
      if (!observed.seedRustTestCharges.every(rustTestCharge)) throw Error("invalid Rust test charge archive");
      const byRun = new Map(observed.seedRustTestCharges.map(row => [row.run, row]));
      // Old landing owners can run this gate before the new owner has
      // imported the archive. Keep the live row if the archive has it too.
      for (const row of rustTestCharges ?? []) byRun.set(row.run, row);
      rustTestCharges = [...byRun.values()];
      rustTestArchiveSeeded = true;
    }
    if (observed.rustTestCharge) {
      const charge = observed.rustTestCharge;
      rustTestCharges = [...(rustTestCharges ?? []).filter(row => row.run !== charge.run), charge];
    }
    if (rustTestCharges && !rustTestCharges.every(rustTestCharge)) throw Error("invalid Rust test charge observation");
    publishCostHistory(file,{steps,jobs,rustTests,rustTestArchiveSeeded,rustTestCharges:rustTestCharges?.slice(-RUST_TEST_CHARGE_SAMPLES)});
    if(current.legacyJobs?.length)console.error(`memory history: migrated ${current.legacyFile} to ${file}; dropped ${current.legacyJobs.length} ambiguous job key(s), kept every supported step row: ${current.legacyJobs.join(", ")}`);
    return;
  } catch (error) { return error instanceof Error ? error.message : String(error); }
  finally {
    unlock?.();
  }
}

/**
 * Removes from the history in `file`, under its lock, each job observation
 * `drop` names (by key, its place among the key's kept peaks, and its bytes),
 * keeps every other row, and publishes the result atomically; a key left with
 * no observation leaves the history. Only this revision's history is written:
 * an older version's file is refused by name. Returns the observations
 * removed, or why nothing was.
 */
export function forgetJobPeaks(file: string, drop: (key: string, index: number, peak: number) => boolean):
  { removed: { key: string; index: number; peak: number }[] } | { refused: string } {
  if (basename(file) !== COST_HISTORY_NAME) return { refused: `${file} is not a ${COST_HISTORY_NAME} history` };
  const unlock = lockHistory(file);
  if (unlock === null) return { refused: `${file} stayed locked for ${LOCK_WAIT_SECONDS} s` };
  try {
    if (!existsSync(file)) return { refused: `${file} is gone` };
    const current = readCostHistory(file, () => {});
    if (current.unsupportedVersion) return { refused: current.unsupportedVersion.message };
    if (current.invalidHistory) return { refused: current.invalidHistory };
    const removed: { key: string; index: number; peak: number }[] = [], jobs = new Map<string, JobPeaks>();
    for (const [key, row] of current.jobs) {
      const kept = row.observations.filter(({ peak }, index) => {
        if (!drop(key, index, peak)) return true;
        removed.push({ key, index, peak });
        return false;
      });
      if (kept.length) jobs.set(key, { basis: row.basis, observations: kept });
    }
    if (removed.length) publishCostHistory(file, { ...current, jobs });
    return { removed };
  } finally { unlock(); }
}

/** Called only while the history's existing flock is held. */
function publishCostHistory(file:string,history:Pick<CostHistory,"steps"|"jobs"|"rustTests"|"rustTestCharges"|"rustTestArchiveSeeded">):void{
  assertWritableState(file,COST_HISTORY_VERSION);
  const pending=`${file}.${process.pid}.${randomUUID()}`;
  const sorted=<T>(map:ReadonlyMap<string,T>)=>Object.fromEntries([...map].sort(([a],[b])=>nameOrder(a,b)));
  const rustTests=history.rustTests&&{units:sorted(history.rustTests.units),widths:Object.fromEntries(history.rustTests.widths)};
  try{writeFileSync(pending,JSON.stringify({version:COST_HISTORY_VERSION,cpu_measure:STEP_CPU_MEASURE,steps:sorted(history.steps),jobs:sorted(history.jobs),rustTests,
    rustTestCharges:history.rustTestCharges,rustTestArchiveSeeded:history.rustTestArchiveSeeded})+"\n",{flag:"wx",mode:0o600});renameSync(pending,file);}
  finally{rmSync(pending,{force:true});}
}

// ---------------------------------------------------------------------------
// Cases.
// ---------------------------------------------------------------------------
// A case's memory is bounded by its own kernel cap (case-memory.ts); nothing
// sizes it, so no case history is kept.
