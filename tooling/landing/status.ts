// Read-only landing status acquisition and reporting, safe to import.
import {join} from 'node:path';
import {FutureStateVersionError} from '../gate/state-version.ts';
import {revParse} from './git.ts';
import {holder} from './lock.ts';
import {describePool,type Pool} from './pool.ts';
import {describeStartFailure,issueOf,landsAlone,membersOf,Queue,SERVICE_UNIT,type Checking,type Entry,type Result,type StartFailure,type Status} from './queue.ts';
const short=(sha:string)=>sha.slice(0,12);

/** A change as the status gives it, with the issue it was submitted for or its task's branch names; `alone` says why it lands by itself, when it does, and `after` the change it lands after. */
export type Change = { id: string; sha: string; branch: string | null; issue: number | null; by: string; first: boolean; submitted_at: string; note: string | null; alone?: string; after?: string };
/** A change of the landing being checked, with its own range once it is on the stack. */
export type BatchMember = Change & { base: string | null; tip: string | null };
/** A change not answered yet and not first in the landing being checked: `landing` names the check it is part of already. */
export type Waiting = Change & { landing?: string };
/** An answer as the status gives it: its times in seconds, as numbers. */
export type Answer = {
  id: string; sha: string; state: Result["state"]; at: string; message: string; branch: string | null; issue: number | null;
  base: string | null; tip: string | null; run: string | null; wall_s: number | null; estimate_s: number | null;
  landing: string[]; deferred: string[]; pending: number; refresh: number;
};
/**
 * The landing check as `status --json` prints it, version 2: the service, the
 * change being checked, the queue, the last day's answers and the recent
 * ones, and main. Times are ISO strings; durations are seconds, as numbers.
 * The text `status` prints is rendered from this, followed by the pool's
 * trees from the pool's own status: the trees are the pool's to report, and
 * reading them costs git work in every tree, so the model never holds them
 * (version 2 dropped version 1's `pool`).
 *
 * Other tools read it (signalbox's Landing tab), so within a version fields
 * are only added; one removed, renamed or reshaped bumps `version`.
 */
export type LandingStatus = {
  version: 2; kind: "landing"; at: string;
  service: { running: boolean; pid: number | null; unit: string; state: Status["state"]; since: string; message: string | null;run:string|null };
  startFailure?: StartFailure;
  checking: (Change & { phase: Checking["phase"] | null; base: string | null; tip: string | null; run: string | null; started_at: string; seconds: number; unprotected: string | null;
    /** Every change of the landing, the first included, in the order they land; the fields beside it are the first one's and the whole range's. */
    batch: BatchMember[] }) | null;
  /** The changes to come, in order. Those checked with the first are here too, marked `landing`: a reader looking for a commit finds it. */
  waiting: Waiting[];
  /** Named waiting records whose version this reader cannot decode. */
  waitingDiagnostics?: string[];
  held: (Change & { message: string;retryWhen?:'disk-capacity' })[];
  /** The answers of the last 24 hours by state, and how long the landed ones' checks took. */
  day: { landed: number; refused: number; held: number; withdrawn: number; median_wall_s: number | null; max_wall_s: number | null };
  /** The newest answers, oldest first. */
  recent: Answer[];
  /** Whether origin has main, by the remote-tracking ref the service's pushes move: the status never asks the network. */
  main: { commit: string | null; pushed: boolean | null };
};

const RECENT = 50;
const DAY_MS = 86_400_000;

export function landingStatus(root: string, home:string, now:number): LandingStatus {
  const queue = new Queue(home), s=queue.status(), pid = holder(join(home, "serve.lock"));
  return describeLandingStatus(queue,pid,now,name=>revParse({root},name),s);
}

export function describeLandingStatus(queue: Queue, pid: number | null, now: number, readRef:(name:string)=>string,s=queue.status()): LandingStatus {
  const change = (e: Entry): Change => {
    const alone = landsAlone(e);
    return { id: e.id, sha: e.sha, branch: e.branch, issue: issueOf(e), by: e.by, first: e.first, submitted_at: e.submitted_at, note: e.note ?? null, ...(alone ? { alone } : {}), ...(e.after ? { after: e.after.id } : {}) };
  };
  const waiting: Waiting[] = [], waitingDiagnostics: string[] = [];
  for (const { record } of queue.waitingRecords()) {
    if (record instanceof FutureStateVersionError) waitingDiagnostics.push(record.message);
    else if (record) waiting.push(change(record));
  }
  const checking = queue.checking(), results = queue.results();
  const batch = checking ? membersOf(checking).map(member => ({ ...change(member), base: member.base ?? null, tip: member.tip ?? null })) : [];
  waiting.unshift(...batch.slice(1).map(({ base: _base, tip: _tip, ...member }) => ({ ...member, landing: checking!.id })));
  const day = results.filter(r => now - Date.parse(r.at) < DAY_MS);
  const walls = day.flatMap(r => r.state === "landed" && typeof r.wall_s === "number" ? [r.wall_s] : []).sort((a, b) => a - b);
  const count = (state: Result["state"]) => day.filter(r => r.state === state).length;
  const ref = (name: string) => { try { return readRef(name); } catch { return null; } };
  const main = ref("refs/heads/main"), remote = ref("refs/remotes/origin/main");
  const startFailure = pid === null ? queue.startFailure() : null;
  return {
    version: 2, kind: "landing", at: new Date(now).toISOString(),
    service: { running: pid !== null, pid, unit: SERVICE_UNIT, state: s.state, since: s.since ?? s.at, message: s.message ?? null,run:s.run??null },
    ...(startFailure && { startFailure }),
    checking: checking && { ...change(checking), phase: checking.phase ?? null, base: checking.base ?? null, tip: checking.tip ?? null, run: checking.run ?? null,
      started_at: checking.started_at, seconds: Math.round((now - Date.parse(checking.started_at)) / 1000), unprotected: checking.unprotected ?? null, batch },
    waiting,
    ...(waitingDiagnostics.length ? { waitingDiagnostics } : {}),
    held: queue.held().map(e => {const answer=queue.result(e.id);return { ...change(e), message: answer?.message ?? "",...(answer?.diskHold?{retryWhen:'disk-capacity' as const}:{}) };}),
    day: { landed: count("landed"), refused: count("refused"), held: count("held"), withdrawn: count("withdrawn"),
      median_wall_s: walls.length ? walls[Math.floor((walls.length - 1) / 2)]! : null, max_wall_s: walls.at(-1) ?? null },
    recent: results.slice(-RECENT).map(r => ({
      id: r.id, sha: r.sha, state: r.state, at: r.at, message: r.message, branch: r.task ?? null, issue: issueOf({ branch: r.task ?? null, issue: r.issue }),
      base: r.base ?? null, tip: r.tip ?? null, run: r.run ?? null, wall_s: r.wall_s ?? null, estimate_s: r.estimate_s ?? null,
      landing: r.landing ?? [], deferred: r.deferred ?? [], pending: r.pending?.length ?? 0, refresh: r.refresh?.length ?? 0,
    })),
    main: { commit: main, pushed: main === null || remote === null ? null : main === remote },
  };
}

const minutes = (seconds: number) => `${(seconds / 60).toFixed(1)} min`;

/** The landing part of the text `status`, from the same model `--json` prints. */
export function statusText(m: LandingStatus): string {
  const lines = [`service: ${m.service.running ? `draining (process ${m.service.pid}, unit ${m.service.unit})` : "not running"}; ${m.service.state} since ${m.service.since}${m.service.message ? `: ${m.service.message}` : ""}`];
  if (m.startFailure) lines.push(`  ${describeStartFailure(m.startFailure)}`);
  const c = m.checking;
  if (c) lines.push(`checking: ${c.id} ${c.branch ?? "(no branch)"} ${c.phase ?? ""}${c.tip ? ` as ${short(c.tip)}` : ""}${c.run ? `, logs ${c.run}` : ""}${c.unprotected ? `; LANDING UNPROTECTED: ${c.unprotected}` : ""}`);
  if (c && c.batch.length > 1) {
    lines.push(`  ${c.batch.length} changes land together, in this order:`);
    c.batch.forEach((e, i) => lines.push(`  ${i + 1}. ${e.id} ${e.branch ?? "(no branch)"}${e.tip ? ` as ${short(e.tip)}` : " joining"}`));
  }
  const waiting = m.waiting.filter(e => !e.landing);
  lines.push(`waiting (${waiting.length}):${waiting.length ? "" : " none"}`);
  waiting.forEach((e, i) => lines.push(`  ${i + 1}. ${e.id} ${e.branch ?? "(no branch)"} by ${e.by}${e.first ? ", first" : ""}${e.alone ? `, alone: ${e.alone}` : ""}${e.after ? `, after ${e.after}` : ""}${e.note ? ` -- ${e.note}` : ""}`));
  for (const diagnosis of m.waitingDiagnostics ?? []) lines.push(`  unreadable waiting record: ${diagnosis}`);
  if (m.held.length) { lines.push(`held (${m.held.length}): ${m.held.every(e=>e.retryWhen==='disk-capacity')?'automatic retry when disk permits; or withdraw':'retry with `check.ts retry <id>` or withdraw'}`); for (const e of m.held) lines.push(`  ${e.id} ${e.branch ?? ""}: ${e.message}${e.retryWhen==='disk-capacity'?' (automatic retry when disk permits)':''}`); }
  const recent = m.recent.slice(-8);
  lines.push(`recent (${recent.length}):`);
  for (const r of recent) lines.push(`  ${r.at.slice(0, 16).replace("T", " ")} ${r.state.padEnd(9)} ${short(r.sha)} ${r.message}`);
  const d = m.day;
  lines.push(`last day: ${d.landed} landed${d.median_wall_s !== null && d.max_wall_s !== null ? ` (median ${minutes(d.median_wall_s)}, longest ${minutes(d.max_wall_s)})` : ""}, ${d.refused} refused, ${d.held} held, ${d.withdrawn} withdrawn`);
  if (m.main.commit && m.main.pushed !== null) lines.push(`main ${short(m.main.commit)}: ${m.main.pushed ? "on origin" : "NOT on origin yet"}`);
  return lines.join("\n");
}

/** The pool's trees as the text `status` prints them, read from the pool, their owner. */
export function poolText(pool:Pick<Pool,'dir'|'statusTrees'>): string {
  return `pool ${pool.dir}:\n${describePool(pool.statusTrees())}`;
}

/** `status --json` prints the model alone; the text `status` adds the pool's trees for people. */
export function reportLandingStatus(model:LandingStatus,output:{json:true}|{pool:Pick<Pool,'dir'|'statusTrees'>}): number {
  console.log('json' in output ? JSON.stringify(model, null, 2) : `${statusText(model)}\n${poolText(output.pool)}`);
  return 0;
}

