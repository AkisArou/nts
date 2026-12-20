// Replays measured gate runs' memory waits under the current step forecast
// (#1678): each wait a run's log reports, decided again by the line's own
// decision (live-admission.ts's `decideStart`) with each running step
// forecast by `stepForecast` from the runs before it, beside the figure the
// line counted then.
//
// A run's summary gives each step's interval and the most it held; its line's
// log gives each start, how long it waited and the forecast admission counted
// for it (the summary's `measured_peak_bytes` is the runaway bound's, which
// differs for the Rust tests); its run log gives each wait's states
// (`waits`, `still waits after N s`: room, available, kept for the landing,
// growth counted and the gate run's own share of it, which a newer runner
// prints with its largest step's part: live-admission.ts's `describeGrowth`).
//
// The logged growth is the baseline both arms keep. The gate run's share was
// its running steps' `jobGrowth` at charges no log recorded, so the replay
// searches every split of charges each step could have held (up to its
// recorded peak) that gives that share, and counts what the current forecast
// gives at the worst and best of them. Every logged size is rounded to its
// last printed digit, so each is an interval, and the message says the room
// was below the floor: the room the line saw is the intersection of the
// printed room's interval, the interval its other figures give, and that
// refusal. The current forecast changes the room by the share counted then
// less the share it counts, each published within a publish step of its
// steps' growth. A wait the current forecast starts at the least room of
// every interval and split is started; at the most room only, unclassifiable.
// The control is the counted figure itself, the room as the line saw it: it
// starts nothing unless a state's figures contradict its logged refusal. A
// state whose share no split reaches, or that names no gate run's share, is
// unclassifiable. The pressure check is not in the log (a room refusal is
// decided first); the replay takes it as low. Nothing in the window was
// logged waiting for pressure.
//
// Before #1678 a summary kept only the most tokens an elastic step held at
// any time, not those it held at its peak: the replay qualifies those runs'
// rows by it, which reads the forecast's evidence at its most favourable.
//
//   node tooling/gate/admission-replay.ts [--runs <dir>] [--since YYYYMMDD] [--until YYYYMMDD]
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { runAsCommand } from "../differential/command-entry/main.ts";
import { decideStart, gib, jobGrowth, START_FLOOR_BYTES, type AdmissionObservation, type Waiter } from "./live-admission.ts";
import { PRIORITIES, type Priority } from "./ranks.ts";
import { KEPT_PEAKS, stepForecast, usableWidth, type CostHistory, type StepCosts } from "./step-scheduling.ts";

/**
 * A step of a replayed run. `forecast` is what admission counted for it (null:
 * never measured), from the line's start record (`forecastFromLine`) or else
 * the summary; `peak` is the most it held, `peakTokens` the tokens it held at
 * that peak or, for a summary from before #1678, the most it held at any time.
 */
export type ReplayStep = { name: string; start: number; wall: number; slots: number; peak: number | null; forecast: number | null; forecastFromLine?: boolean;
  elastic: boolean; peakTokens: number | null };
export type ReplayStart = { step: string; at: number; waited: number };
/**
 * One state of a wait, as the run's log reports it, `after` seconds into it:
 * the room (below the floor, as the message says) and how far its print may
 * be off, available memory, the landing's kept headroom and the growth the
 * line counted, how far room worked out from those three may be off by their
 * prints, and the gate run's share of that growth (null when the log does not
 * name it) with how far its print may be off.
 */
export type ReplayState = { step: string; after: number; roomBytes: number; roomRoundingBytes: number; availableBytes: number; keptBytes: number;
  growthBytes: number; figuresRoundingBytes: number; gateGrowthBytes: number | null; roundingBytes: number };
export type ReplayRun = { run: string; started: number; rank: Priority; slots: number; frontends: number; peakBytes: number | null;
  steps: readonly ReplayStep[]; starts: readonly ReplayStart[]; states: readonly ReplayState[] };

export type ReplayReport = {
  runs: number; starts: number; waits: number; waitedS: number;
  /** Wait states, and why those not replayed were not. */
  states: { replayed: number; unattributed: number; unexplained: number; searchExceeded: number };
  /** The counted figure, the room as the line saw it: the waits and states it starts, those whose logged figures contradict their logged refusal (both should be none). */
  control: { waits: number; states: number };
  /** Waits the current forecast starts at every charge split, the seconds they would have saved, and those it starts at some splits only. */
  forecast: { waits: number; savedS: number; unclassifiable: number };
  /** Starts whose running steps' level is below the sum of their recorded peaks, by each figure, and by the forecast where the counted figure was not. */
  below: { counted: number; forecast: number; forecastOnly: number };
  /** Started waits after which the run reaching its running steps' and the starter's recorded peaks at once could have left under 2 GiB. */
  bounded: number;
  /** Steps whose counted forecast came from the line's start record, and those that fell back to the summary's. */
  forecastFrom: { line: number; summary: number };
};

const GiB = 2 ** 30, MiB = 2 ** 20, SYSTEM_BYTES = 2 * GiB, PUBLISH_STEP = 64 * MiB, MOST_SPLITS = 50_000;
const sum = (values: readonly number[]) => values.reduce((total, value) => total + value, 0);

/** A step's growth still to come as a gate run counts it (step-scheduling.ts's partsToCome). */
const growthAt = (forecast: number | null, charge: number) => jobGrowth({ peakBytes: forecast, toCome: null }, charge);

/** One linear piece of a step's charge range: its counted growth spans [lo, hi], and the current forecast's is `at + ratio × (growth − from)`. */
type Piece = { lo: number; hi: number; from: number; at: number; ratio: number };

/** The pieces of charge 0..most over which both growths are linear in the charge (each forecast breaks them). */
function piecesOf(counted: number | null, current: number | null, most: number): Piece[] {
  const breaks = [...new Set([0, most, ...[counted, current].filter((bytes): bytes is number => bytes !== null && bytes > 0 && bytes < most)])].sort((a, b) => a - b);
  if (breaks.length === 1) { const v = growthAt(counted, 0); return [{ lo: v, hi: v, from: v, at: growthAt(current, 0), ratio: 0 }]; }
  const pieces: Piece[] = [];
  for (let index = 0; index + 1 < breaks.length; index++) {
    const a = breaks[index]!, b = breaks[index + 1]!, m1 = a + (b - a) / 4, m2 = b - (b - a) / 4;
    const v1 = growthAt(counted, m1), v2 = growthAt(counted, m2), w1 = growthAt(current, m1), w2 = growthAt(current, m2);
    const slope = (v2 - v1) / (m2 - m1), wSlope = (w2 - w1) / (m2 - m1);
    const va = v1 + slope * (a - m1), vb = v1 + slope * (b - m1), wa = w1 + wSlope * (a - m1);
    pieces.push({ lo: Math.min(va, vb), hi: Math.max(va, vb), from: va, at: wa, ratio: slope === 0 ? 0 : wSlope / slope });
  }
  return pieces;
}

/**
 * The least and most growth the current forecast gives a gate run's running
 * steps over every split of charges (each at most its recorded peak) whose
 * counted growth is `share` within `tolerance`; null when no split reaches it,
 * undefined when the splits are too many to search.
 */
export function growthBounds(steps: readonly { counted: number | null; current: number | null; most: number }[], share: number,
  tolerance: number): { min: number; max: number } | null | undefined {
  const options = steps.map(step => piecesOf(step.counted, step.current, step.most));
  if (options.reduce((count, pieces) => count * pieces.length, 1) > MOST_SPLITS) return undefined;
  let min = Infinity, max = -Infinity;
  const choice: Piece[] = [];
  type Item = { lo: number; hi: number; ratio: number };
  const visit = (index: number) => {
    if (index < options.length) { for (const piece of options[index]!) { choice[index] = piece; visit(index + 1); } return; }
    // One coupling constraint over boxes: from each piece's least growth, fill by ratio; the rounding slack has ratio zero.
    const items: Item[] = [...choice.map(piece => ({ lo: piece.lo, hi: piece.hi, ratio: piece.ratio })), { lo: -tolerance, hi: tolerance, ratio: 0 }];
    const least = sum(items.map(item => item.lo)), most = sum(items.map(item => item.hi));
    if (share < least || share > most) return;
    const base = sum(choice.map(piece => piece.at + piece.ratio * (piece.lo - piece.from)));
    const fill = (order: (a: Item, b: Item) => number) => {
      let left = share - least, value = base;
      for (const item of [...items].sort(order)) { const take = Math.min(left, item.hi - item.lo); value += take * item.ratio; left -= take; }
      return value;
    };
    max = Math.max(max, fill((a, b) => b.ratio - a.ratio));
    min = Math.min(min, fill((a, b) => a.ratio - b.ratio));
  };
  visit(0);
  return min === Infinity ? null : { min, max };
}

/** The replay of `runs` (any order): each run forecast from the runs that started before it. */
export function replayWaits(runs: readonly ReplayRun[]): ReplayReport {
  const report: ReplayReport = { runs: runs.length, starts: 0, waits: 0, waitedS: 0, states: { replayed: 0, unattributed: 0, unexplained: 0, searchExceeded: 0 },
    control: { waits: 0, states: 0 }, forecast: { waits: 0, savedS: 0, unclassifiable: 0 }, below: { counted: 0, forecast: 0, forecastOnly: 0 }, bounded: 0,
    forecastFrom: { line: 0, summary: 0 } };
  const rows = new Map<string, { peaks: number[]; tokens: number[] }>();
  for (const run of [...runs].sort((a, b) => a.started - b.started)) {
    const history: CostHistory = { jobs: new Map(), steps: new Map([...rows].map(([name, row]): [string, StepCosts] =>
      [name, { memory: { unit: "token", peaks: row.peaks.slice(-KEPT_PEAKS), tokens: row.tokens.slice(-KEPT_PEAKS) } }])) };
    const current = (step: ReplayStep): number | null => {
      if (!step.elastic) return step.forecast;
      const width = usableWidth({ slots: step.slots, fe: true }, { slots: run.slots, frontends: run.frontends });
      return stepForecast(history, step.name, { unit: "token", width }) ?? step.forecast;
    };
    const running = (at: number, except: string) => run.steps.filter(step => step.name !== except && step.start <= at && at < step.start + step.wall * 1000);
    for (const start of run.starts) {
      report.starts++;
      const S = running(start.at, start.step), recorded = sum(S.map(step => step.peak ?? 0));
      const counted = sum(S.map(step => step.forecast ?? 0)), level = sum(S.map(step => current(step) ?? 0));
      if (counted + 1 < recorded) report.below.counted++;
      if (level + 1 < recorded) { report.below.forecast++; if (!(counted + 1 < recorded)) report.below.forecastOnly++; }
      if (!(start.waited >= 1)) continue;
      report.waits++; report.waitedS += start.waited;
      const from = start.at - start.waited * 1000, starter = run.steps.find(step => step.name === start.step);
      const states = run.states.filter(state => state.step === start.step && state.after <= start.waited + 1).sort((a, b) => a.after - b.after);
      let controlStarted = false, admitted = false, possible = false;
      for (const state of states) {
        // The room the line saw: within its print's rounding and its other figures', and below the floor, as the message says.
        const figured = state.availableBytes - state.keptBytes - state.growthBytes;
        const roomLow = Math.max(state.roomBytes - state.roomRoundingBytes, figured - state.figuresRoundingBytes);
        const roomHigh = Math.min(state.roomBytes + state.roomRoundingBytes, figured + state.figuresRoundingBytes, START_FLOOR_BYTES - 1);
        // The control: the counted figure leaves the room as the line saw it, and starts only if the figures contradict the refusal.
        if (roomLow > roomHigh || startsAt(run.rank, state, state.growthBytes, roomLow)) { report.control.states++; controlStarted = true; continue; }
        if (state.gateGrowthBytes === null) { report.states.unattributed++; continue; }
        const share = state.gateGrowthBytes, steps = running(from + state.after * 1000, start.step), tolerance = state.roundingBytes + PUBLISH_STEP;
        const bounds = growthBounds(steps.map(step => ({ counted: step.forecast, current: current(step), most: step.peak ?? run.peakBytes ?? 32 * GiB })),
          share, tolerance);
        if (bounds === undefined) { report.states.searchExceeded++; continue; }
        if (bounds === null) { report.states.unexplained++; continue; }
        report.states.replayed++;
        // The current forecast keeps every other job's logged growth and changes the gate run's share alone: the room grows by the share
        // counted then less the share counted now, each published within a publish step of its steps' growth.
        const others = state.growthBytes - share;
        const worst = roomLow + (share - state.roundingBytes) - (bounds.max + PUBLISH_STEP);
        const best = roomHigh + (share + state.roundingBytes) - Math.max(0, bounds.min - PUBLISH_STEP);
        if (!admitted && startsAt(run.rank, state, others + bounds.max + PUBLISH_STEP, worst)) {
          admitted = true; report.forecast.waits++; report.forecast.savedS += start.waited - state.after;
          // What the run held then is at least its steps' counted forecasts less their share: each step's charge is at least its forecast less its growth.
          const held = Math.max(0, sum(steps.map(step => step.forecast ?? 0)) - share - tolerance);
          // Not capped by the run's own peak: starting the step earlier overlaps peaks the original schedule kept apart.
          const joint = sum(steps.map(step => step.peak ?? 0)) + (starter?.peak ?? 0);
          if (roomLow + share - state.roundingBytes - Math.max(0, joint - held) < SYSTEM_BYTES) report.bounded++;
        }
        if (startsAt(run.rank, state, others + Math.max(0, bounds.min - PUBLISH_STEP), best)) possible = true;
      }
      if (controlStarted) report.control.waits++;
      if (!admitted && possible) report.forecast.unclassifiable++;
    }
    for (const step of run.steps) {
      if (step.forecastFromLine) report.forecastFrom.line++; else report.forecastFrom.summary++;
      if (!step.elastic || !step.peak || !step.peakTokens) continue;
      const row = rows.get(step.name) ?? { peaks: [], tokens: [] };
      row.peaks.push(Math.ceil(step.peak / step.peakTokens)); row.tokens.push(step.peakTokens);
      rows.set(step.name, row);
    }
  }
  return report;
}

/** Whether the line's decision starts a step of `rank` at `state`'s kept memory with its run counting `toCome`, leaving `room`. */
function startsAt(rank: Priority, state: ReplayState, toCome: number, room: number): boolean {
  const self: Waiter = { id: "replayed", rank, arrived: 0, pid: 1, boot: "", start: "", what: "replayed" };
  const observation: AdmissionObservation = { availableBytes: room + state.keptBytes + toCome, memoryFullAvg10: 0, landingChargeBytes: null, landingP90Bytes: 0,
    landingPeaks: { whole: 0, legacy: 0, wholeBytes: 0, legacyBytes: 0 }, landingProtectionBytes: state.keptBytes,
    growth: [{ id: "run", what: "the replayed run", rank, bytes: toCome }] };
  return decideStart(self, [self], observation).start;
}

const SIZE = /(-?[\d.]+) ([MG])iB/;
const bytesOf = (text: string) => { const match = SIZE.exec(text)!; return Math.round(Number(match[1]) * (match[2] === "G" ? GiB : MiB)); };
/** Half the last printed digit of a logged size. */
const roundingOf = (text: string) => { const match = SIZE.exec(text)!; const decimals = match[1]!.split(".")[1]?.length ?? 0; return (match[2] === "G" ? GiB : MiB) * 0.5 * 10 ** -decimals; };
const WAIT = /memory: (\S+) of gate run (\S+) (?:waits|still waits after (\d+) s) \(([a-z-]+)\): (-?[\d.]+ [MG]iB) of room \(([\d.]+ [MG]iB) available(?:, ([\d.]+ [MG]iB) kept for the landing)?(?:, ([\d.]+ [MG]iB) still to come for (\d+) started jobs?, most for (.+?) \(([\d.]+ [MG]iB)(?:; its largest step: [a-z0-9-]+, [\d.]+ [MG]iB|: its key's peak less what it holds)?\))?\) is below the /;

/** A measured run folder as the replay reads it; null without its summary or line log. Without its run log its waits report no state. */
export function readRun(dir: string, run: string): ReplayRun | null {
  const summaryFile = join(dir, "summary.json"), live = join(dir, "ledger", "live"), log = join(dir, "full-check.log");
  if (!existsSync(summaryFile) || !existsSync(live)) return null;
  const summary = JSON.parse(readFileSync(summaryFile, "utf8")) as {
    started: string; budget?: { slots: number; frontends: number }; memory?: { priority?: string; peak_bytes?: number };
    steps: { name: string; started_at?: string; wall: number; slots: number; elastic?: boolean; peak_tokens?: number;
      memory?: { peak_bytes: number | null; peak_tokens?: number | null; measured_peak_bytes: number | null } }[] };
  const rank = summary.memory?.priority as Priority | undefined;
  if (rank === undefined || !PRIORITIES.includes(rank)) return null;
  const starts: ReplayStart[] = [], admitted = new Map<string, number | null>();
  for (const day of readdirSync(live).sort()) for (const line of readFileSync(join(live, day), "utf8").split("\n")) {
    if (!line.includes('"start"')) continue;
    let record: { kind?: string; what?: string; at?: string; waited_s?: number; forecast?: { peak_bytes?: number | null } };
    try { record = JSON.parse(line); } catch { continue; }
    if (record.kind !== "start" || !record.what?.includes(" of gate run ")) continue;
    const step = record.what.split(" of gate run ")[0]!;
    starts.push({ step, at: Date.parse(record.at!), waited: record.waited_s ?? 0 });
    if (record.forecast && "peak_bytes" in record.forecast) admitted.set(step, record.forecast.peak_bytes ?? null);
  }
  const steps: ReplayStep[] = summary.steps.filter(step => step.started_at).map(step => ({ name: step.name, start: Date.parse(step.started_at!), wall: step.wall,
    slots: step.slots, peak: step.memory?.peak_bytes ?? null, forecast: admitted.has(step.name) ? admitted.get(step.name)! : step.memory?.measured_peak_bytes ?? null,
    forecastFromLine: admitted.has(step.name), elastic: step.elastic ?? false, peakTokens: step.memory?.peak_tokens ?? step.peak_tokens ?? null }));
  const states: ReplayState[] = [];
  for (const line of existsSync(log) ? readFileSync(log, "utf8").split("\n") : []) {
    const match = WAIT.exec(line);
    if (!match) continue;
    const growth = match[8] ? bytesOf(match[8]) : 0, jobs = match[9] ? Number(match[9]) : 0;
    // The gate run's share: all of it when it is the only started job, its own figure when the log names it as the most.
    const gateGrowthBytes = jobs === 0 ? 0 : jobs === 1 ? growth : match[10] === `gate run ${match[2]}` ? bytesOf(match[11]!) : null;
    states.push({ step: match[1]!, after: match[3] ? Number(match[3]) : 0, roomBytes: bytesOf(match[5]!), roomRoundingBytes: roundingOf(match[5]!),
      availableBytes: bytesOf(match[6]!), keptBytes: match[7] ? bytesOf(match[7]) : 0, growthBytes: growth,
      figuresRoundingBytes: sum([match[6], match[7], match[8]].map(text => text ? roundingOf(text) : 0)), gateGrowthBytes,
      roundingBytes: match[8] ? (jobs > 1 && match[11] ? roundingOf(match[11]) : roundingOf(match[8])) : 0 });
  }
  return { run, started: Date.parse(summary.started), rank, slots: summary.budget?.slots ?? 24, frontends: summary.budget?.frontends ?? 24,
    peakBytes: summary.memory?.peak_bytes ?? null, steps, starts, states };
}

/** The report as Markdown. */
export function describeReplay(report: ReplayReport): string {
  const s = report.states;
  return [`${report.runs} runs, ${report.starts} step starts, ${report.waits} waits for memory (${Math.round(report.waitedS)} s).`, "",
    "| figure | waits started | seconds saved | waits started at some charge splits only | starts below recorded peaks |",
    "| --- | ---: | ---: | ---: | ---: |",
    `| counted then (control) | ${report.control.waits} | – | – | ${report.below.counted} |`,
    `| stepForecast | ${report.forecast.waits} | ${Math.round(report.forecast.savedS)} | ${report.forecast.unclassifiable} | ${report.below.forecast} (${report.below.forecastOnly} where the counted figure was not) |`,
    "",
    `Wait states replayed: ${s.replayed}. Not replayed: ${report.control.states} whose logged figures contradict their logged refusal (the control's starts), ${s.unattributed} naming no gate run's share, ` +
    `${s.unexplained} whose share no split of charges up to the steps' recorded peaks reaches, ${s.searchExceeded} with too many splits to search. ` +
    `Every logged size is taken as the interval its print allows, and each room as below the floor, as its message says. Of the waits started, ${report.bounded} could have left under ${gib(SYSTEM_BYTES)} had the run then reached its recorded peaks at once. ` +
    `Counted forecasts: ${report.forecastFrom.line} step(s) from the line's start records, ${report.forecastFrom.summary} from the summary. ` +
    `A state is started when the line's decision leaves at least ${gib(START_FLOOR_BYTES)} of room.`].join("\n") + "\n";
}

function main(argv: readonly string[]): number {
  const option = (name: string, fallback: string) => { const index = argv.indexOf(name); return index < 0 ? fallback : argv[index + 1] ?? fallback; };
  const root = option("--runs", join(homedir(), ".cache/nts-full-check/runs")), since = option("--since", "00000000"), until = option("--until", "99999999");
  const runs: ReplayRun[] = [];
  for (const name of readdirSync(root).sort()) {
    const day = /-(\d{8})T\d{6}Z$/.exec(name)?.[1];
    if (day === undefined || day < since || day > until) continue;
    const run = readRun(join(root, name), name);
    if (run) runs.push(run);
  }
  process.stdout.write(describeReplay(replayWaits(runs)));
  return 0;
}

runAsCommand(import.meta.url, () => main(process.argv.slice(2)));
