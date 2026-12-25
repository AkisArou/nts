// Removes the job peaks that were never measured from the histories the
// machine's line names: a one-time repair, run only with the owner's approval.
//
//   node tooling/gate/forget-forecasts.ts                  # list the rows, change nothing
//   node tooling/gate/forget-forecasts.ts --apply <sha256> # remove exactly that list
//
// # Why
//
// Before #1802, a job whose nested claims summed past its forecast recorded
// that sum (a forecast) as its key's measured peak. Nested under its own key,
// the next run's children each forecast it, and the recorded figure grew about
// fourfold a run: hir-compare reached 331.8 GiB on a 31 GiB machine on 12-25
// and held the line for up to 48 minutes. Measured peaks are now the only
// thing a history records (job-admission.ts), and a peak above the machine is
// ignored (step-scheduling.ts's `possibleJobPeak`), but a recorded forecast
// below the machine's memory still forecasts until KEPT_PEAKS newer runs of its
// key in its tree push it out, and a tree that has not rebased still reads the
// impossible rows. This removes them.
//
// # What a row is
//
// A forecast row is a job observation whose bytes equal, to the byte, the
// high-water mark of one started job's `nested-forecast-miss` log records for
// the same key: the figure that job recorded. A sample never equals one. A row
// above the machine's MemTotal is impossible. Every other row is kept. The log
// is read once, and a missing or malformed log refuses: nothing is guessed.
//
// The dry run prints one tab-separated line per row (history, key, the row's
// place among the key's peaks, bytes, and the evidence, whose job description
// is quoted as JSON so a multi-line one keeps its row) and the list's
// SHA-256. `--apply` takes that SHA-256: it recomputes the list, refuses unless
// it is the one reviewed, removes those rows under each history's own lock
// (step-scheduling.ts's `forgetJobPeaks`) and writes a receipt beside the log.
//
// Exit status: 0 listed or applied; 1 a history refused a removal; 2 refused
// (usage, a missing or malformed log, a list that is not the one reviewed).
import { createHash } from "node:crypto";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { basename, join } from "node:path";
import { durableRecord } from "./durable-record.ts";
import { hostObservations } from "./host-observations.ts";
import { gib, lineDir, LOG_DIR, LOG_VERSION } from "./live-admission.ts";
import { COST_HISTORY_NAME, forgetJobPeaks, possibleJobPeak, sharedHistories } from "./step-scheduling.ts";
import { runAsCommand } from "../differential/command-entry/main.ts";

/** One started job's forecast high-water mark: the figure it recorded as its key's peak. */
export type ForecastMark = { readonly key: string; readonly bytes: number; readonly id: string; readonly at: string; readonly what: string };
/** A row to remove: where it is, and why. */
export type ForgottenRow = { readonly history: string; readonly key: string; readonly index: number; readonly peak: number; readonly reason: string };

export class ForgetRefusal extends Error {}

const LOG_DAY = /^\d{4}-\d{2}-\d{2}\.jsonl$/;
const bytes = (value: unknown): value is number => Number.isSafeInteger(value) && (value as number) > 0;

/**
 * Every started job's `nested-forecast-miss` high-water mark in `line`'s log,
 * read once. A missing log, an unparsable line or a miss record without its
 * id, key, bytes and time refuses by file and line.
 */
export function forecastMarks(line: string): ForecastMark[] {
  const log = join(line, LOG_DIR);
  if (!existsSync(log)) throw new ForgetRefusal(`the line's log ${log} is missing`);
  const days = readdirSync(log).filter(name => LOG_DAY.test(name)).sort();
  if (!days.length) throw new ForgetRefusal(`the line's log ${log} has no day`);
  const marks = new Map<string, ForecastMark>();
  for (const day of days) {
    readFileSync(join(log, day), "utf8").split("\n").forEach((text, at) => {
      if (!text.trim()) return;
      const where = `${join(log, day)}:${at + 1}`;
      let record: unknown;
      try { record = JSON.parse(text); } catch { throw new ForgetRefusal(`${where} is not JSON`); }
      if (typeof record !== "object" || record === null || Array.isArray(record)) throw new ForgetRefusal(`${where} is not a log record`);
      const row = record as Record<string, unknown>;
      if (row.version !== LOG_VERSION || typeof row.kind !== "string" || typeof row.at !== "string")
        throw new ForgetRefusal(`${where} is not a version ${LOG_VERSION} log record`);
      if (row.kind !== "nested-forecast-miss") return;
      if (typeof row.id !== "string" || typeof row.key !== "string" || !bytes(row.peak_bytes))
        throw new ForgetRefusal(`${where}: a nested-forecast-miss record without its id, key and bytes`);
      const was = marks.get(row.id);
      if (was !== undefined && was.key !== row.key) throw new ForgetRefusal(`${where}: job ${row.id} named key ${was.key} before`);
      if (was === undefined || row.peak_bytes > was.bytes)
        marks.set(row.id, { key: row.key, bytes: row.peak_bytes, id: row.id, at: row.at, what: typeof row.what === "string" ? row.what : "" });
    });
  }
  return [...marks.values()];
}

/** The rows of the histories `line` names that are recorded forecasts (`marks`) or above `machineBytes`, in a stable order. */
export function forgottenRows(line: string, marks: readonly ForecastMark[], machineBytes: number): ForgottenRow[] {
  const byRow = new Map<string, ForecastMark>();
  for (const mark of marks) if (!byRow.has(`${mark.key}\t${mark.bytes}`)) byRow.set(`${mark.key}\t${mark.bytes}`, mark);
  const rows: ForgottenRow[] = [];
  for (const { file, history } of sharedHistories(line)) {
    if (basename(file) !== COST_HISTORY_NAME) continue;
    for (const [key, row] of history.jobs) {
      row.observations.forEach(({ peak }, index) => {
        const mark = byRow.get(`${key}\t${peak}`);
        const reason = mark ? `forecast of ${mark.id} at ${mark.at}: ${JSON.stringify(mark.what)}`
          : possibleJobPeak(peak, machineBytes) ? null : `above the machine's ${machineBytes} B`;
        if (reason !== null) rows.push({ history: file, key, index, peak, reason });
      });
    }
  }
  return rows.sort((a, b) => a.history < b.history ? -1 : a.history > b.history ? 1 : a.key < b.key ? -1 : a.key > b.key ? 1 : a.index - b.index);
}

/** The listing a person reviews, one tab-separated line per row, and its SHA-256. */
export function listing(rows: readonly ForgottenRow[]): { text: string; sha256: string } {
  const text = rows.map(row => [row.history, row.key, row.index, row.peak, gib(row.peak), row.reason].join("\t") + "\n").join("");
  return { text, sha256: createHash("sha256").update(text).digest("hex") };
}

/** Removes `rows` (the reviewed list) from their histories; the rows each history removed, and its refusal if any. */
export function forget(rows: readonly ForgottenRow[]): { removed: ForgottenRow[]; refused: string[] } {
  const removed: ForgottenRow[] = [], refused: string[] = [];
  for (const history of new Set(rows.map(row => row.history))) {
    const mine = rows.filter(row => row.history === history);
    const result = forgetJobPeaks(history, (key, index, peak) => mine.some(row => row.key === key && row.index === index && row.peak === peak));
    if ("refused" in result) { refused.push(result.refused); continue; }
    removed.push(...mine.filter(row => result.removed.some(gone => gone.key === row.key && gone.index === row.index && gone.peak === row.peak)));
  }
  return { removed, refused };
}

function main(argv: readonly string[], env: NodeJS.ProcessEnv = process.env): number {
  const apply = argv[0] === "--apply" ? argv[1] : undefined;
  if (!(argv.length === 0 || (argv.length === 2 && apply !== undefined && /^[0-9a-f]{64}$/.test(apply)))) {
    process.stderr.write("usage: node tooling/gate/forget-forecasts.ts [--apply <sha256 of the reviewed list>]\n");
    return 2;
  }
  const line = lineDir(env), machine = hostObservations(env).memory().totalBytes;
  let rows: ForgottenRow[];
  try { rows = forgottenRows(line, forecastMarks(line), machine); }
  catch (error) {
    if (!(error instanceof ForgetRefusal)) throw error;
    process.stderr.write(`forget-forecasts: ${error.message}; nothing removed\n`);
    return 2;
  }
  const list = listing(rows);
  process.stdout.write(list.text);
  process.stdout.write(`${rows.length} row(s), machine ${machine} B, list sha256 ${list.sha256}\n`);
  if (apply === undefined) return 0;
  if (apply !== list.sha256) {
    process.stderr.write(`forget-forecasts: the list is not the one reviewed (${apply}); nothing removed\n`);
    return 2;
  }
  const { removed, refused } = forget(rows);
  const at = new Date(hostObservations(env).wallNow()).toISOString();
  const receipt = join(line, "receipts", `forget-forecasts-${at.replace(/[:.]/g, "-")}.json`);
  durableRecord(receipt, { version: 1, at, list_sha256: list.sha256, machine_bytes: machine, removed, refused });
  for (const why of refused) process.stderr.write(`forget-forecasts: kept: ${why}\n`);
  process.stdout.write(`removed ${removed.length} of ${rows.length} row(s); receipt ${receipt}\n`);
  return refused.length ? 1 : 0;
}

runAsCommand(import.meta.url, () => main(process.argv.slice(2)));
