// Replays measured gate runs' memory waits under the current step forecast
// (#1678): each wait a run's log reports, decided again by the line's own
// decision (live-admission.ts's `decideStart`) with each running step
// forecast by `stepForecast` from the runs before it, beside the figure the
// line counted then.
//
// A run's summary gives each step's interval, the most it held, the forecast
// the line counted and, for an elastic step, the tokens it held at most; its
// log gives each wait's states (`waits`, `still waits after N s`: available,
// kept for the landing, growth counted); its line's log gives each start and
// how long it waited. What the run held at a wait is that counted level less
// the growth the log reports. A step's history rows come from the runs
// replayed before it, so a run is forecast only from what came before it; a
// step with none keeps the figure the line counted.
//
// No joint charge is recorded before #1678's timeline, so a run's joint peak
// after a start is bounded only by its running steps' recorded peaks summed:
// the report sets each forecast's level against that bound beside the
// current rule's, and counts the admitted waits that the bound (capped by
// the run's own peak) would have taken below the system's 2 GiB.
//
//   node tooling/gate/admission-replay.ts [--runs <dir>] [--since YYYYMMDD] [--until YYYYMMDD]
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { runAsCommand } from "../differential/command-entry/main.ts";
import { decideStart, gib, START_FLOOR_BYTES, type AdmissionObservation, type Waiter } from "./live-admission.ts";
import { PRIORITIES, type Priority } from "./ranks.ts";
import { KEPT_PEAKS, stepForecast, usableWidth, type CostHistory, type StepCosts } from "./step-scheduling.ts";

export type ReplayStep = { name: string; start: number; wall: number; slots: number; peak: number | null; forecast: number | null; elastic: boolean; peakTokens: number | null };
export type ReplayStart = { step: string; at: number; waited: number };
/** One state of a wait, as the run's log reports it, `after` seconds into it. */
export type ReplayState = { step: string; after: number; availableBytes: number; keptBytes: number; growthBytes: number };
export type ReplayRun = { run: string; started: number; rank: Priority; slots: number; frontends: number; peakBytes: number | null;
  steps: readonly ReplayStep[]; starts: readonly ReplayStart[]; states: readonly ReplayState[] };

export type ReplayReport = {
  runs: number; starts: number; waits: number; waitedS: number;
  /** Waits the line's own decision admits at a reported state, by the figure it counted then (a check of the reconstruction) and by the current forecast. */
  admitted: { counted: number; forecast: number }; savedS: { counted: number; forecast: number };
  /** Starts whose running steps' level is below the sum of their recorded peaks, by each figure, and by the forecast where the counted figure was not. */
  below: { counted: number; forecast: number; forecastOnly: number };
  /** Admitted waits where the running steps and the starter at their recorded peaks at once (capped by the run's peak) would have left under 2 GiB. */
  bounded: { counted: number; forecast: number };
};

const GiB = 2 ** 30, SYSTEM_BYTES = 2 * GiB;
const sum = (values: readonly number[]) => values.reduce((total, value) => total + value, 0);

/** The replay of `runs` (any order): each run forecast from the runs that started before it. */
export function replayWaits(runs: readonly ReplayRun[]): ReplayReport {
  const report: ReplayReport = { runs: runs.length, starts: 0, waits: 0, waitedS: 0, admitted: { counted: 0, forecast: 0 }, savedS: { counted: 0, forecast: 0 },
    below: { counted: 0, forecast: 0, forecastOnly: 0 }, bounded: { counted: 0, forecast: 0 } };
  const rows = new Map<string, { peaks: number[]; tokens: number[] }>();
  for (const run of [...runs].sort((a, b) => a.started - b.started)) {
    const history: CostHistory = { jobs: new Map(), steps: new Map([...rows].map(([name, row]): [string, StepCosts] =>
      [name, { memory: { unit: "token", peaks: row.peaks.slice(-KEPT_PEAKS), tokens: row.tokens.slice(-KEPT_PEAKS) } }])) };
    const forecast = (step: ReplayStep): number => {
      if (!step.elastic) return step.forecast ?? 0;
      const width = usableWidth({ slots: step.slots, fe: true }, { slots: run.slots, frontends: run.frontends });
      return stepForecast(history, step.name, { unit: "token", width }) ?? step.forecast ?? 0;
    };
    const running = (at: number, except: string) => run.steps.filter(step => step.name !== except && step.start <= at && at < step.start + step.wall * 1000);
    for (const start of run.starts) {
      report.starts++;
      const S = running(start.at, start.step), recorded = sum(S.map(step => step.peak ?? 0));
      const counted = sum(S.map(step => step.forecast ?? 0)), level = sum(S.map(forecast));
      if (counted + 1 < recorded) report.below.counted++;
      if (level + 1 < recorded) { report.below.forecast++; if (!(counted + 1 < recorded)) report.below.forecastOnly++; }
      if (!(start.waited >= 1)) continue;
      report.waits++; report.waitedS += start.waited;
      const from = start.at - start.waited * 1000, starter = run.steps.find(step => step.name === start.step);
      const states = run.states.filter(state => state.step === start.step && state.after <= start.waited + 1).sort((a, b) => a.after - b.after);
      for (const [kind, figure] of [["counted", (steps: readonly ReplayStep[]) => sum(steps.map(step => step.forecast ?? 0))], ["forecast", (steps: readonly ReplayStep[]) => sum(steps.map(forecast))]] as const) {
        for (const state of states) {
          const at = from + state.after * 1000, steps = running(at, start.step);
          const held = Math.max(0, sum(steps.map(step => step.forecast ?? 0)) - state.growthBytes);
          const toCome = Math.max(0, figure(steps) - held);
          if (!startsAt(run.rank, state, toCome)) continue;
          report.admitted[kind]++; report.savedS[kind] += start.waited - state.after;
          const joint = Math.min(run.peakBytes ?? Infinity, sum(steps.map(step => step.peak ?? 0)) + (starter?.peak ?? 0));
          if (state.availableBytes - state.keptBytes - Math.max(0, joint - held) < SYSTEM_BYTES) report.bounded[kind]++;
          break;
        }
      }
    }
    for (const step of run.steps) {
      if (!step.elastic || !step.peak || !step.peakTokens) continue;
      const row = rows.get(step.name) ?? { peaks: [], tokens: [] };
      row.peaks.push(Math.ceil(step.peak / step.peakTokens)); row.tokens.push(step.peakTokens);
      rows.set(step.name, row);
    }
  }
  return report;
}

/** Whether the line's decision starts a step of `rank` at `state`, its run counting `toCome` still to come. */
function startsAt(rank: Priority, state: ReplayState, toCome: number): boolean {
  const self: Waiter = { id: "replayed", rank, arrived: 0, pid: 1, boot: "", start: "", what: "replayed" };
  const observation: AdmissionObservation = { availableBytes: state.availableBytes, memoryFullAvg10: 0, landingChargeBytes: null, landingP90Bytes: 0,
    landingPeaks: { whole: 0, legacy: 0, wholeBytes: 0, legacyBytes: 0 }, landingProtectionBytes: state.keptBytes,
    growth: [{ id: "run", what: "the replayed run", rank, bytes: toCome }] };
  return decideStart(self, [self], observation).start;
}

const SIZE = /(-?[\d.]+) ([MG])iB/;
const bytesOf = (text: string) => { const match = SIZE.exec(text)!; return Math.round(Number(match[1]) * (match[2] === "G" ? GiB : 2 ** 20)); };
const WAIT = /memory: (\S+) of gate run \S+ (?:waits|still waits after (\d+) s) \(([a-z-]+)\): (-?[\d.]+ [MG]iB) of room \(([\d.]+ [MG]iB) available(?:, ([\d.]+ [MG]iB) kept for the landing)?(?:, ([\d.]+ [MG]iB) still to come)?/;

/** A measured run folder as the replay reads it; null without its summary or line log. Without its run log its waits report no state. */
export function readRun(dir: string, run: string): ReplayRun | null {
  const summaryFile = join(dir, "summary.json"), live = join(dir, "ledger", "live"), log = join(dir, "full-check.log");
  if (!existsSync(summaryFile) || !existsSync(live)) return null;
  const summary = JSON.parse(readFileSync(summaryFile, "utf8")) as {
    started: string; budget?: { slots: number; frontends: number }; memory?: { priority?: string; peak_bytes?: number };
    steps: { name: string; started_at?: string; wall: number; slots: number; elastic?: boolean; peak_tokens?: number; memory?: { peak_bytes: number | null; measured_peak_bytes: number | null } }[] };
  const rank = summary.memory?.priority as Priority | undefined;
  if (rank === undefined || !PRIORITIES.includes(rank)) return null;
  const steps = summary.steps.filter(step => step.started_at).map(step => ({ name: step.name, start: Date.parse(step.started_at!), wall: step.wall, slots: step.slots,
    peak: step.memory?.peak_bytes ?? null, forecast: step.memory?.measured_peak_bytes ?? null, elastic: step.elastic ?? false, peakTokens: step.peak_tokens ?? null }));
  const starts: ReplayStart[] = [];
  for (const day of readdirSync(live).sort()) for (const line of readFileSync(join(live, day), "utf8").split("\n")) {
    if (!line.includes('"start"')) continue;
    let record: { kind?: string; what?: string; at?: string; waited_s?: number };
    try { record = JSON.parse(line); } catch { continue; }
    if (record.kind !== "start" || !record.what?.includes(" of gate run ")) continue;
    starts.push({ step: record.what.split(" of gate run ")[0]!, at: Date.parse(record.at!), waited: record.waited_s ?? 0 });
  }
  const states: ReplayState[] = [];
  for (const line of existsSync(log) ? readFileSync(log, "utf8").split("\n") : []) {
    const match = WAIT.exec(line);
    if (!match) continue;
    states.push({ step: match[1]!, after: match[2] ? Number(match[2]) : 0, availableBytes: bytesOf(match[5]!), keptBytes: match[6] ? bytesOf(match[6]) : 0,
      growthBytes: match[7] ? bytesOf(match[7]) : 0 });
  }
  return { run, started: Date.parse(summary.started), rank, slots: summary.budget?.slots ?? 24, frontends: summary.budget?.frontends ?? 24,
    peakBytes: summary.memory?.peak_bytes ?? null, steps, starts, states };
}

/** The report as a Markdown table. */
export function describeReplay(report: ReplayReport): string {
  return [`${report.runs} runs, ${report.starts} step starts, ${report.waits} waits for memory (${Math.round(report.waitedS)} s).`, "",
    "| figure | waits admitted | seconds saved | starts below recorded peaks | admitted waits under 2 GiB by recorded peaks |",
    "| --- | ---: | ---: | ---: | ---: |",
    `| counted then (reconstruction check) | ${report.admitted.counted} | ${Math.round(report.savedS.counted)} | ${report.below.counted} | ${report.bounded.counted} |`,
    `| stepForecast | ${report.admitted.forecast} | ${Math.round(report.savedS.forecast)} | ${report.below.forecast} (${report.below.forecastOnly} where the counted figure was not) | ${report.bounded.forecast} |`,
    "", `A state is admitted when the line's decision leaves at least ${gib(START_FLOOR_BYTES)} of room.`].join("\n") + "\n";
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
