import {assertWritableState,FutureStateVersionError} from '../gate/state-version.ts';
import {withStateLock,versionedRecord,withStateWrite} from '../gate/state-file.ts';
// The landing queue: one durable file per change waiting to land, taken in
// order into one landing at a time against the newest main, each change
// answered by a result file of its own.
//
//   <home>/queue/<key>.json     waiting, in key order; a revert from the full
//                               check sorts first (`first`)
//   <home>/checking.json        the landing being checked now: its first change
//                               and every change of it (`members`)
//   <home>/held/<id>.json       a change whose check could not finish for a
//                               reason only a person can clear
//   <home>/results/<id>.json    every answer: landed, refused, withdrawn, held
//   <home>/withdraw/<id>        a withdrawal asked while the change is checked
//   <home>/status.json          what the service is doing
//   <home>/service-start.json   the latest service start and its retry, if due
//
// Every write is durable (durable-record.ts): a crash leaves either the old
// file or the new one, never half of one, and the service resumes from them.
//
// `submit` queues a change and makes sure a service drains the queue; the
// full check calls it with `first` to put a revert ahead of every change.
import { spawn, spawnSync } from "node:child_process";
import { randomUUID } from "node:crypto";
import { closeSync, existsSync, mkdirSync, openSync, readFileSync, rmSync } from "node:fs";
import {LANDING_HOME} from './layout.ts';
import { queueJsonFiles as files, readQueueJson as readJson } from "./queue-receipts.ts";
import { RELEASE_WAKE_FILE, type ReleaseWake } from "./release-wake.ts";
export {LANDING_HOME} from './layout.ts';
export { readLandedSpan } from "./queue-receipts.ts";
import { join } from "node:path";
import { systemdEnvironment } from "../gate/environment.ts";
import { INFRASTRUCTURE_PROBE_BOUND_MS } from "../gate/infrastructure-probe.ts";
import { transientUnit, userManager, userManagerFailure } from "../gate/user-manager.ts";
import { fileLockDeadline, lockFileSync } from "../differential/file-lock.ts";
import { CPU_WEIGHT, OOM_SCORE, RANK_SLICES } from "../gate/ranks.ts";
import { revParse, sharedCheckout } from "./git.ts";
import { holder, processIdentity } from "./lock.ts";
import { issueOfBranch } from "../tasks/branch.ts";
import type { InventoryPublication } from "./inventories.ts";

export type Entry = {
  version: 1; id: string; sha: string;
  /** The task's branch, deleted when the change lands; null when it has none. */
  branch: string | null;
  /** The issue it closes when no commit of it names that issue; absent, its branch's (issueOf). */
  issue?: number;
  /** The tree it was submitted from, when it was a tree. */
  tree: string | null;
  first: boolean; submitted_at: string; by: string; note?: string;
  /** Manual retry changes queue order while retaining the submission time. */
  queued_at?: string;
  /** Why it lands by itself, never beside another change: its submitter asked, or a red it shared had no one change at fault. */
  alone?: string;
  /** The change it was submitted to land after (`--after`): it lands once that one has, or in the same landing behind it, and ends when that one does. */
  after?: { id: string; sha: string };
  first_checking_at?: string;
  /** The latest completed selection for this queue id. */
  selected_at?: string;
};
/** A change of the landing being checked. Its own range, once it is on the stack: from the change before it (main, for the first) to itself. */
export type Member = Entry & { base?: string; tip?: string };
/**
 * The landing being checked: its first change's entry, and the landing's own
 * facts, whose range runs from main to the top of the stack. `members` holds
 * every change of it, in queue order (absent in a record from before several
 * landed together); each leaves as it is answered or put back.
 */
export type Checking = Entry & { started_at: string; base?: string; tip?: string; run?: string; phase?: "checking" | "landing"; inventoryPublication?: InventoryPublication | null;
  members?: Member[];
  /** Why the landing's kernel protection could not be raised for this check (service.ts's protectLanding); its answer carries it. */
  unprotected?: string };
/** The current run belongs to checking; its queue history follows the entry. */
function entryOf(current:Entry | Member | Checking):Entry{
  const {started_at,base:_b,tip:_t,run:_r,phase:_p,inventoryPublication:_inventory,unprotected:_unprotected,members:_members,...entry}=current as Checking;
  return started_at===undefined?entry:{...entry,first_checking_at:entry.first_checking_at??started_at};
}
/** The changes of a landing, in queue order; a record from before several landed together is of one. */
export function membersOf(checking: Checking): Member[] {
  if (checking.members) return checking.members;
  const { base, tip } = checking;
  return [{ ...entryOf(checking), ...(base ? { base } : {}), ...(tip ? { tip } : {}) }];
}
/** The same landing with other changes: the first one's entry leads it. */
function withMembers(checking: Checking, members: Member[]): Checking {
  const { started_at, base, tip, run, phase, inventoryPublication, unprotected } = checking;
  return { ...entryOf(members[0]!), started_at, base, tip, run, phase, inventoryPublication, unprotected, members };
}
/** Why a change lands by itself, or undefined when others may land beside it. A full-check revert waits for nothing but its own check. */
export function landsAlone(entry: Entry): string | undefined {
  return entry.alone ?? (entry.by === "full-check" && entry.first ? "a full-check revert" : undefined);
}
/** The issue a change belongs to: the one it was submitted for, else the one its branch names. */
export function issueOf(change: { branch: string | null; issue?: number }): number | null {
  return change.issue ?? (change.branch === null ? null : issueOfBranch(change.branch));
}
export type State = "landed" | "refused" | "withdrawn" | "held";
export type Result = {
  version: 1; id: string; sha: string; state: State; message: string; at: string;
  /** Absent in older results; null denotes a phase with no recorded start or selection. */
  submitted_at?: string; first_checking_at?: string | null; selected_at?: string | null;
  /** Source-owned answer identity; wall time is display data only. */
  answerNonce?:string;
  /** The exact ordinary hold withdrawn by a controller decision. */
  withdrawnHold?: string;
  /** The task's branch the change came from (Entry.branch); absent in answers from before it was kept. */
  task?: string | null;
  /** The issue it was submitted for (Entry.issue), when that was said. */
  issue?: number;
  /** The change's own range on main; `commits` are base..tip, the change as it landed. */
  base?: string; tip?: string; commits?: string[]; run?: string;
  /** Every change the same check answered for, by id, when there was more than one. */
  batch?: string[];
  /** The check ran without the landing's kernel protection, and why (Checking.unprotected). */
  unprotected?: string;
  landing?: string[]; deferred?: string[]; estimate_s?: number; wall_s?: number;
  /** The slow-listed tooling test files this change reached, which only the full check runs. */
  deferred_tests?: string[];
  /** Rows written after landing, and native refresh requests the full check answers: recordLines in run.ts. */
  pending?: string[]; refresh?: string[]; pushed?: boolean; branch?: unknown; pool?: string | null;
  /** Drained work that automatically returns at its original arrival once
   * its target's filesystem is back at or above its floor (statfs). */
  diskHold?:DiskHold;
};
/** The statfs reading a build was set aside by: its target, below its filesystem's floor. */
export type DiskHold = { target: string; freeBytes: number; floorBytes: number; mount: string };
export type Status = { version: 1; state: "idle" | "checking" | "landing" | "held"; at: string; id?: string; sha?: string; message?: string; run?: string; since?: string };
export type StartFailure = { message: string; at: string; retryAt: string };
export type ServiceWake = { state: "ready" | "failed"; message: string };
export type Submission<E extends Entry | null = Entry | null> = { entry: E; service: ServiceWake | null };
export const describeStartFailure = (failure: StartFailure): string =>
  `${failure.message}; next start attempt from ${failure.retryAt}`;
type StartReceipt = { version: 1; failure: (StartFailure & { delayMs: number }) | null; detached?: { pid: number; identity: string } };
const FIRST_START_RETRY_MS = 5_000;
const MAX_START_RETRY_MS = 60_000;

/** A checked withdrawal cannot determine whether this waiting row belongs to it. */
export class UnreadableWaitingSubmissionError extends Error {
  readonly path: string;
  constructor(path: string, cause?: FutureStateVersionError) {
    super(cause?.message ?? `cannot read waiting submission ID from ${path}`, { cause });
    this.path = path;
  }
}

const now = () => new Date().toISOString();

/** The queue owns transaction order; the store owns its state and clock. */
export type QueueEffects = {
  mkdir(path: string): void;
  mutate<T>(lock: string, write: () => T): T;
  record(path: string, value: unknown, lock: string): void;
  remove(path: string, lock: string): void;
  assertWritable(path: string): void;
  read(path: string): string;
  readJson: typeof readJson;
  exists(path: string): boolean;
  files: typeof files;
  now: typeof now;
  uuid(): string;
};
type Placement = { branch?: string | null; tree?: string | null; first?: boolean; by?: string; note?: string; alone?: string; issue?: number;
  /** The commit it lands after: queued, landed or refused, else the submission is refused. */
  after?: string;
  /** Give back the entry this commit already waits under, instead of a second one. */
  same?: boolean };
export type HoldExpectation = { id: string; answerNonce: string };
export type WithdrawOptions = { once?: boolean; held?: HoldExpectation; mayWithdraw?: () => boolean };
export type AnswerOptions = { liveOnly?: boolean; excluding?: string };
export const isLandingEntryId = (id: string): boolean => /^[0-9a-f]{12}-[0-9a-f]{8,32}$/.test(id);
let publishingBeforeEnqueue = false;

export const liveQueueEffects: Readonly<QueueEffects> = {
  mkdir: path => mkdirSync(path, { recursive: true }),
  mutate: withStateLock,
  record: (path, value, lock) => versionedRecord(path, 1, value, lock),
  remove(path, lock) { if (existsSync(path)) withStateWrite(path, 1, () => rmSync(path, { force: true }), lock); },
  assertWritable: path => assertWritableState(path, 1),
  read: path => readFileSync(path, "utf8"),
  readJson, exists: existsSync, files, now, uuid: randomUUID,
};

export class Queue {
  readonly home: string;
  private readonly effects: QueueEffects;
  constructor(home: string, effects = liveQueueEffects) {
    this.effects = effects;
    this.home = home;
    for (const dir of ["queue", "held", "results", "withdraw"]) effects.mkdir(this.path(dir));
  }
  private path(...parts: string[]) {
    if (publishingBeforeEnqueue) throw Error("the before-enqueue callback cannot access the landing queue");
    return join(this.home, ...parts);
  }
  private mutate<T>(write:()=>T):T {return this.effects.mutate(this.path("queue-state"),write);}
  /** Publish a caller's pinned decision without racing landing's main update. */
  withPublicationLock(write: () => boolean): boolean { return this.mutate(write); }
  private record(path:string,value:unknown):void {this.effects.record(path,value,this.path("queue-state"));}
  private remove(path:string):void {this.effects.remove(path,this.path("queue-state"));}

  /** Queue `sha` to land. `first` puts it ahead of every change waiting (the full check's reverts). */
  submit(sha: string, options: Placement = {}): Entry {
    return this.mutate(() => (options.same ? this.open(sha) : undefined) ?? this.enqueue(sha, options));
  }

  /** The newest entry of `sha` that can still land. */
  private open(sha: string): Entry | undefined {
    return [...this.members(), ...this.waiting(), ...this.held()].findLast(entry => entry.sha === sha && !this.withdrawRequested(entry.id));
  }
  private predecessor(sha: string): { id: string; sha: string } {
    const { id } = this.open(sha) ?? this.find(sha)?.entry ?? this.results().findLast(result => result.sha === sha) ?? {};
    if (!id) throw Error(`${sha.slice(0, 12)} is neither queued nor landed, so nothing can land after it`);
    return { id, sha };
  }
  /** Whether the queue still has an entry: by its file, so one it cannot read is not taken for lost. */
  private keeps(id: string): boolean {
    return this.members().some(member => member.id === id) || this.effects.exists(this.path("held", `${id}.json`)) ||
      this.effects.files(this.path("queue")).some(name => name.endsWith(`-${id}.json`));
  }
  /** What the change `entry` lands after leaves it: free to land, also in a landing `beside` it; waiting; or ended, with it or because the queue lost it. */
  turn(entry: Entry, beside: readonly Entry[] = []): "free" | "waits" | "ended" {
    const { after } = entry;
    if (!after || beside.some(other => other.id === after.id)) return "free";
    const state = this.result(after.id)?.state;
    return state === "landed" ? "free" : state === "refused" || state === "withdrawn" || !this.keeps(after.id) ? "ended" : "waits";
  }
  /** Answer every change whose predecessor was refused, withdrawn or lost, and so each one behind it. */
  endFollowers(): Result[] {
    return this.mutate(() => {
      const answers: Result[] = [];
      for (;;) {
        const checking = this.members();
        const entry = [...this.waiting(), ...this.held()].find(one => this.turn(one) === "ended" && !checking.some(member => member.id === one.id));
        if (!entry) return answers;
        const { id } = entry.after!, ended = this.result(id);
        const why = ended?.state === "refused" || ended?.state === "withdrawn" ? `was ${ended.state}: ${ended.message}` : "the queue no longer has: submit both again";
        answers.push(this.answer(entry, { state: "withdrawn", message: `withdrawn: it lands after ${id}, which ${why}` }));
        this.remove(this.waitingPath(entry));
      }
    });
  }

  /** A reserved entry can publish its owner's state just before it becomes runnable. */
  submitOnce(sha: string, options: Placement & { id?: string; unlessLive?: string; beforeEnqueue?: () => undefined }): Entry | null {
    return this.mutate(() => {
      this.checkCommit(sha);
      if (options.id !== undefined) {
        const { id } = options;
        if (!isLandingEntryId(id) || !id.startsWith(`${sha.slice(0, 12)}-`)) throw Error(`invalid entry ID ${id} for ${sha}`);
        const existing = this.find(id)?.entry ?? this.result(id);
        if (existing && existing.sha !== sha) throw Error(`entry ${id} already belongs to ${existing.sha}`);
        if (existing) return null;
        if (options.unlessLive && (this.liveAnswer(sha) || (options.unlessLive !== sha && this.liveAnswer(options.unlessLive))))
          throw Error(`an attempt for ${sha} or ${options.unlessLive} is still live`);
        if (options.beforeEnqueue) {
          publishingBeforeEnqueue = true;
          try {
            if (options.beforeEnqueue() !== undefined) throw Error("the before-enqueue callback must be synchronous");
          } finally {
            publishingBeforeEnqueue = false;
          }
        }
        return this.enqueue(sha, options, id);
      }
      if (this.members().some(member => member.sha === sha) || this.waiting().some(entry => entry.sha === sha) ||
        this.held().some(entry => entry.sha === sha) || this.results().some(result => result.sha === sha)) return null;
      return this.enqueue(sha, options);
    });
  }

  private checkCommit(sha: string): void {
    if (!/^[0-9a-f]{40,64}$/.test(sha)) throw new Error(`submit wants a full commit id, not ${sha}`);
  }
  private enqueue(sha: string, options: Placement, id = `${sha.slice(0, 12)}-${this.effects.uuid().slice(0, 8)}`): Entry {
    this.checkCommit(sha);
    const first = options.first === true, after = options.after === undefined ? undefined : this.predecessor(options.after);
    const entry: Entry = { version: 1, id, sha, branch: options.branch ?? null,
      tree: options.tree ?? null, first, submitted_at: this.effects.now(), by: options.by ?? "agent", ...(options.note ? { note: options.note } : {}), ...(options.alone ? { alone: options.alone } : {}), ...(options.issue === undefined ? {} : { issue: options.issue }), ...(after ? { after } : {}) };
    this.record(this.waitingPath(entry), entry);
    return entry;
  }
  // `0-` sorts ahead of `1-`; among equals, by time and then id.
  private key(entry: Entry): string {
    return `${entry.first ? 0 : 1}-${String(Date.parse(entry.queued_at ?? entry.submitted_at)).padStart(15, "0")}-${entry.id}`;
  }
  private waitingPath(entry: Entry): string {
    return this.path("queue", `${this.key(entry)}.json`);
  }

  /** What a withdrawn change of the landing leaves behind, but for its place in `checking.json`. */
  private checkedWithdrawalPaths(entry: Entry): string[] {
    // Ordering keys can change while a submission's ID remains the same.
    const waiting: string[] = [];
    for (const { path, record } of this.waitingRecords()) {
      if (record instanceof FutureStateVersionError) throw new UnreadableWaitingSubmissionError(path, record);
      if (typeof record?.id !== "string" || !record.id) throw new UnreadableWaitingSubmissionError(path);
      if (record.id === entry.id) waiting.push(path);
    }
    return [...waiting, this.path("held", `${entry.id}.json`), this.path("withdraw", entry.id)];
  }

  /** Read every waiting record in order, preserving version refusals at their path. */
  *waitingRecords(): IterableIterator<{ path: string; record: Entry | FutureStateVersionError | null }> {
    for (const name of this.effects.files(this.path("queue"))) {
      const path = this.path("queue", name);
      let record: Entry | FutureStateVersionError | null;
      try { record = this.effects.readJson<Entry>(path); }
      catch (error) {
        if (!(error instanceof FutureStateVersionError)) throw error;
        record = error;
      }
      yield { path, record };
    }
  }

  /** The changes waiting, in the order they will be checked. */
  waiting(): Entry[] {
    const entries: Entry[] = [];
    for (const { record } of this.waitingRecords()) {
      if (record instanceof FutureStateVersionError) throw record;
      if (record) entries.push(record);
    }
    return entries;
  }
  /** Move the next waiting change whose turn it is to `checking.json`; null when there is none. */
  take(): Checking | null {
    return this.mutate(()=>{
      for (const name of this.effects.files(this.path("queue"))) {
        const entry = this.effects.readJson<Entry>(this.path("queue", name));
        if (!entry) { this.remove(this.path("queue", name)); continue; }
        if (this.turn(entry) !== "free") continue;
        const started_at = this.effects.now();
        const taken: Entry = { ...entry, first_checking_at: entry.first_checking_at ?? started_at };
        const checking: Checking = { ...taken, started_at, phase: "checking", members: [taken] };
        this.record(this.path("checking.json"), checking);
        this.remove(this.path("queue", name));
        return checking;
      }
      return null;
    });
  }
  checking(): Checking | null { return this.effects.readJson<Checking>(this.path("checking.json")); }
  /** The changes of the landing being checked, in queue order. */
  members(): Member[] {
    const checking = this.checking();
    return checking ? membersOf(checking) : [];
  }
  private landing(): Checking {
    const current = this.checking();
    if (!current) throw new Error("no change is being checked");
    return current;
  }
  update(fields: Partial<Checking>): Checking {
    return this.mutate(()=>{
      const current = this.landing();
      // The selection answers for every change of the landing.
      const { selected_at } = fields;
      const next = { ...current, ...fields,
        ...(selected_at ? { members: membersOf(current).map(member => ({ ...member, selected_at })) } : {}) };
      this.record(this.path("checking.json"), next);
      return next;
    });
  }
  /** Take the next waiting change into the landing being checked; null when none waits, or it or a change already there lands alone. */
  join(): Member | null {
    return this.mutate(() => {
      const current = this.landing(), members = membersOf(current);
      if (members.some(landsAlone)) return null;
      for (const { path, record } of this.waitingRecords()) {
        if (record instanceof FutureStateVersionError) throw record;
        // An interrupted retry leaves a second key for one submission; the landing already owns it.
        if (record && members.some(member => member.id === record.id)) { this.remove(path); continue; }
        // A change that lands after one outside this landing holds nobody up.
        if (record && this.turn(record, members) !== "free") continue;
        if (!record || landsAlone(record)) return null;
        const member: Member = { ...record, first_checking_at: record.first_checking_at ?? this.effects.now() };
        this.record(this.path("checking.json"), withMembers(current, [...members, member]));
        this.remove(path);
        return member;
      }
      return null;
    });
  }
  /** Put a change of the landing on its stack, over `base`: the landing's range now ends at its tip. */
  stack(id: string, base: string, tip: string): void {
    this.mutate(() => {
      const current = this.landing();
      const members = membersOf(current).map(member => member.id === id ? { ...member, base, tip } : member);
      this.record(this.path("checking.json"), { ...current, base: members[0]!.base, tip, phase: "checking", members });
    });
  }
  /** Take answered or returned changes out of the landing, which ends with its last one. */
  private leave(current: Checking, gone: ReadonlySet<string>): void {
    const members = membersOf(current), rest = members.filter(member => !gone.has(member.id));
    if (!rest.length) this.remove(this.path("checking.json"));
    else if (rest.length < members.length) this.record(this.path("checking.json"), withMembers(current, rest));
  }
  /**
   * Put changes of the landing being checked back in their own places in the
   * queue, every one by default: ahead of what was queued after them, behind a
   * revert. `alone` says why they land by themselves from here on. A change
   * whose withdrawal is already answered is only cleaned up.
   */
  requeue(options: { ids?: readonly string[]; alone?: string } = {}): Entry[] {
    return this.mutate(()=>{
      const current = this.checking();
      if (!current) return [];
      const { ids, alone } = options;
      const leaving = membersOf(current).filter(member => !ids || ids.includes(member.id));
      const steps = leaving.map(member => {
        // A crash after the marker unlink leaves checking as the cleanup owner.
        // The durable answer still forbids a replay of this check.
        if (this.result(member.id)?.state === "withdrawn") return { cleanup: this.checkedWithdrawalPaths(member) };
        return { again: { ...entryOf(member), ...(alone ? { alone } : {}) } satisfies Entry, cleanup: [this.path("held", `${member.id}.json`)] };
      });
      for (const { cleanup } of steps) for (const path of cleanup) this.effects.assertWritable(path);
      for (const { again, cleanup } of steps) {
        if (again) this.record(this.waitingPath(again), again);
        for (const path of cleanup) this.remove(path);
      }
      this.leave(current, new Set(leaving.map(member => member.id)));
      return steps.flatMap(({ again }) => again ? [again] : []);
    });
  }

  /** Answer `entry`: its result is durable before it leaves `checking.json`. */
  answer(entry: Entry, result: Omit<Result, "version" | "id" | "sha" | "at" | "task" | "answerNonce" | "submitted_at" | "first_checking_at" | "selected_at">,options:{retainChecking?:boolean}={}): Result {
    return this.mutate(()=>{
      if(options.retainChecking&&result.state!=='held')throw Error('only a held check can retain its checking owner');
      // Validate every existing destination before publishing any part of a
      // transition; an incompatible checking/held record cannot leave an answer.
      const checking=this.checking();
      const member = checking ? membersOf(checking).find(one => one.id === entry.id) : undefined;
      const cleanup = result.state === "withdrawn" && member ? this.checkedWithdrawalPaths(member) : undefined;
      const destinations = cleanup ? [...cleanup, this.path("checking.json")] : [this.path("withdraw", entry.id), this.path("held", `${entry.id}.json`)];
      const leave = () => { if (checking && member) this.leave(checking, new Set([entry.id])); };
      for (const path of [this.path("results", `${entry.id}.json`), ...destinations]) this.effects.assertWritable(path);
      if (cleanup) {
        const prior = this.result(entry.id);
        if (prior?.state === "withdrawn") {
          for (const path of cleanup) this.remove(path);
          leave();
          return prior;
        }
      }
      const history = entryOf(member ?? entry);
      const unprotected = member ? checking!.unprotected : undefined;
      const loud = unprotected ? { message: `${result.message}; LANDING UNPROTECTED: ${unprotected}`, unprotected } : {};
      const full: Result = { version: 1, id: entry.id, sha: entry.sha, at: this.effects.now(), task: entry.branch, ...(entry.issue === undefined ? {} : { issue: entry.issue }), ...result, ...loud, answerNonce:this.effects.uuid(),
        submitted_at: history.submitted_at, first_checking_at: history.first_checking_at ?? null, selected_at: history.selected_at ?? null };
      this.record(this.path("results", `${entry.id}.json`), full);
      if (cleanup) {
        // Retire the marker while checking still owns cleanup. After a crash,
        // requeue can finish this sequence from the durable answer alone.
        for (const path of cleanup) this.remove(path);
        leave();
        return full;
      }
      if (result.state === "held") this.record(this.path("held", `${entry.id}.json`), history);
      else this.remove(this.path("held",`${entry.id}.json`));
      if (!options.retainChecking) leave();
      // A held cancellation has not proved its drain. Keep the request so a
      // repeated withdrawal cannot turn live ownership into a terminal answer.
      if(result.state!=="held")this.remove(this.path("withdraw", entry.id));
      return full;
    });
  }
  result(id: string): Result | null { return this.effects.readJson<Result>(this.path("results", `${id}.json`)); }
  results(): Result[] {
    return this.effects.files(this.path("results")).map(name => this.effects.readJson<Result>(this.path("results", name))).filter((r): r is Result => r !== null)
      .sort((a, b) => a.at < b.at ? -1 : a.at > b.at ? 1 : 0);
  }
  held(): Entry[] {
    return this.effects.files(this.path("held")).map(name => this.effects.readJson<Entry>(this.path("held", name))).filter((e): e is Entry => e !== null);
  }
  /** Queue a held change again, at the front. */
  retry(id: string): Entry {
    return this.mutate(()=>{
      const entry = this.effects.readJson<Entry>(this.path("held", `${id}.json`));
      if (!entry) throw new Error(`no held change ${id}`);
      if (this.result(id)?.state === "withdrawn") throw Error(`withdrawal of ${id} is already recorded`);
      if(this.withdrawRequested(id))throw Error(`withdrawal of ${id} has not drained; its check cannot be retried`);
      if (this.members().some(member => member.id === id)) throw Error(`still checking under ${id}; its check cannot be retried`);
      const again: Entry = { ...entryOf(entry), first: true, queued_at: this.effects.now() };
      this.record(this.waitingPath(again), again);
      this.remove(this.path("held", `${id}.json`));
      return again;
    });
  }
  /** A readiness observation cannot resurrect a withdrawal or a newer answer. */
  retryDiskReady(id:string,answerNonce:string):Entry|null{
    return this.mutate(()=>{
      const held=this.effects.readJson<Entry>(this.path('held',`${id}.json`)),answer=this.result(id);
      if(!held||answer?.state!=='held'||!answer.answerNonce||answer.answerNonce!==answerNonce||!answer.diskHold||this.withdrawRequested(id))return null;
      const entry=entryOf(held);
      this.record(this.waitingPath(entry),entry);
      this.remove(this.path('held',`${id}.json`));
      return entry;
    });
  }

  /** The entry an id or a commit (or its prefix) names, waiting, checked or held. */
  find(asked: string): { entry: Entry; where: "waiting" | "checking" | "held" } | null {
    const match = (e: Entry) => e.id === asked || (asked.length >= 7 && e.sha.startsWith(asked));
    const member = this.members().find(match);
    if (member) return { entry: member, where: "checking" };
    for (const e of this.waiting()) if (match(e)) return { entry: e, where: "waiting" };
    for (const e of this.held()) if (match(e)) return { entry: e, where: "held" };
    return null;
  }

  /** Observe ownership and the answer together, including while a disk-held
   * ID returns to waiting with its old result still on disk. */
  answerFor(asked: string, options: AnswerOptions = {}): Result | "waiting" | null {
    return this.mutate(() => {
      const live = this.liveAnswer(asked, options.excluding);
      if (live || options.liveOnly) return live;
      if (isLandingEntryId(asked)) return this.result(asked);
      return this.results().filter(result => result.sha === asked && result.id !== options.excluding).at(-1) ?? null;
    });
  }

  private liveAnswer(asked: string, excluding?: string): Result | "waiting" | null {
    const matches = (entry: Entry) => entry.id !== excluding && (entry.id === asked || entry.sha === asked);
    if (this.members().some(matches) || this.waiting().some(matches)) return "waiting";
    let ordinary: Result | null = null;
    for (const entry of this.held().filter(matches)) {
      const result = this.result(entry.id);
      if (result?.state !== "held") continue;
      if (result.diskHold) return "waiting";
      if (!ordinary || result.at >= ordinary.at) ordinary = result;
    }
    return ordinary;
  }

  /**
   * Withdraw a change: one waiting or held is answered at once; the one being
   * checked is cancelled and answered only after its owned work drains. Its
   * check was of every change it landed with, so the others are checked again
   * without it (service.ts).
   * Publication and this request share the same lock: after main advances,
   * a withdrawal is too late rather than a promise that it cannot land.
   * A held expectation permits only that ordinary hold or replay of its receipt.
   */
  withdraw(asked: string, options: WithdrawOptions = {}): "withdrawn" | "requested" | "too-late" | "unknown" {
    return this.mutate(()=>{
      if (options.held) {
        const { id, answerNonce } = options.held;
        if (!isLandingEntryId(id)) return "unknown";
        const prior = this.result(id);
        if (!prior || (prior.sha !== asked && id !== asked)) return "unknown";
        if (prior.state === "withdrawn" && prior.withdrawnHold === answerNonce) {
          this.remove(this.path("held", `${id}.json`));
          return "withdrawn";
        }
        const found = this.find(id);
        if (found?.where !== "held" || found.entry.sha !== prior.sha || prior.state !== "held" ||
            prior.answerNonce !== answerNonce || prior.diskHold || this.withdrawRequested(id)) return "unknown";
        if (this.liveAnswer(prior.sha, id) || options.mayWithdraw?.() === false) return "unknown";
        this.answer(found.entry, { state: "withdrawn", withdrawnHold: answerNonce, message: "withdrawn by the full check after a hold" });
        return "withdrawn";
      }
      const found = this.find(asked);
      if (!found) {
        const results = this.results().filter(e => e.id === asked || (asked.length >= 7 && e.sha.startsWith(asked)));
        if (results.some(e => e.state === "landed")) return "too-late";
        if (options.once && results.some(e => e.state === "withdrawn")) return "withdrawn";
        return "unknown";
      }
      if(found.where==='checking'&&this.checking()?.phase==='landing')return 'too-late';
      if (found.where === "held" && this.result(found.entry.id)?.state === "withdrawn") {
        this.remove(this.path("held", `${found.entry.id}.json`));
        return options.once ? "withdrawn" : "unknown";
      }
      if(found.where==='held'&&this.result(found.entry.id)?.diskHold){
        this.answer(found.entry,{state:'withdrawn',message:'withdrawn while waiting for disk: its run already drained'});return 'withdrawn';
      }
      if(found.where==='checking'||found.where==='held'&&this.withdrawRequested(found.entry.id)){
        if (!options.once || !this.withdrawRequested(found.entry.id)) {
          this.record(this.path('withdraw',found.entry.id),{version:1,at:this.effects.now(),request:this.effects.uuid()});
        }
        return 'requested';
      }
      for (const dir of ["queue", "held"]) for (const name of this.effects.files(this.path(dir))) {
        if (this.effects.readJson<Entry>(this.path(dir, name))?.id === found.entry.id) this.remove(this.path(dir, name));
      }
      this.answer(found.entry, { state: "withdrawn", message: "withdrawn before it was checked" });
      return "withdrawn";
    });
  }
  withdrawRequested(id: string): boolean { return this.effects.exists(this.path("withdraw", id)); }
  withdrawalMarker(id:string):string|undefined{
    try{return this.effects.read(this.path('withdraw',id));}
    catch(error){if((error as NodeJS.ErrnoException).code==='ENOENT')return;throw error;}
  }

  /** The final withdrawal check, of every change of the landing `id` leads,
   * and main's compare-and-swap are one queue transition. A failed
   * compare-and-swap restores the cancellable phase. The published tip is the
   * last change's: the inventory commit on top of the stack lands with it. */
  publish<T extends {ok:boolean}>(id:string,advance:()=>T,inventoryPublication?:InventoryPublication):{withdrawn:true}|{withdrawn:false;result:T}{
    return this.mutate(()=>{
      const current=this.checking();
      if(current?.id!==id||current.phase==='landing')throw Error(`no cancellable landing check ${id}`);
      if(membersOf(current).some(member=>this.withdrawRequested(member.id)))return {withdrawn:true};
      const members=membersOf(current);
      this.update({phase:'landing',...(inventoryPublication?{tip:inventoryPublication.tip,inventoryPublication,members:[...members.slice(0,-1),{...members.at(-1)!,tip:inventoryPublication.tip}]}:{})});
      const result=advance();
      if(!result.ok)this.update({phase:'checking',tip:current.tip,inventoryPublication:null,members});
      return {withdrawn:false,result};
    });
  }

  status(): Status { return this.effects.readJson<Status>(this.path("status.json")) ?? { version: 1, state: "idle", at: this.effects.now() }; }
  setStatus(fields: Omit<Status, "version" | "at">): void {
    return this.mutate(()=>{
      const previous = this.status();
      const since = previous.state === fields.state && previous.id === fields.id ? previous.since ?? previous.at : this.effects.now();
      this.record(this.path("status.json"), { version: 1, at: this.effects.now(), since, ...fields });
    });
  }

  private startReceipt(): StartReceipt | null {
    return this.effects.readJson<StartReceipt>(this.path("service-start.json"));
  }

  private recordStartFailure(message: string, delayMs: number): StartFailure {
    const at = this.effects.now(), receiptPath = this.path("service-start.json");
    const failure = { message, at, retryAt: new Date(Date.parse(at) + delayMs).toISOString(), delayMs };
    this.effects.record(receiptPath, { version: 1, failure } satisfies StartReceipt, receiptPath);
    return failure;
  }

  /** Record that a started service refused to run, for everyone who waits on
   * it: its launcher only saw the unit start. The launch lock comes first, so
   * the launcher's own receipt cannot replace this one. Only a person can
   * mend it, so the next start waits the longest delay. */
  serviceRefused(reason: string): void {
    const receiptPath = this.path("service-start.json");
    const lock = lockFileSync(this.path("service-launch.lock"), receiptPath, fileLockDeadline());
    try { this.recordStartFailure(`${SERVICE_UNIT} refused to start: ${reason}`, MAX_START_RETRY_MS); }
    finally { lock?.release(); }
  }

  private needsService(): boolean {
    return !!this.checking() || [...this.waitingRecords()].some(({ record }) => !record || record instanceof FutureStateVersionError || this.turn(record) !== "waits") ||
      this.held().some(entry => this.result(entry.id)?.diskHold !== undefined);
  }

  /** Read the outstanding failure without contacting the user manager. */
  startFailure(): StartFailure | null {
    const failure = this.startReceipt()?.failure;
    if (!failure || serviceRunning(this.home) || !this.needsService()) return null;
    const { message, at, retryAt } = failure;
    return { message, at, retryAt };
  }

  /** Wake the same durable work on submit or on a later poll. A separate lock
   * serializes launchers without holding the queue's mutation lock across a
   * user-manager call. A contending poll leaves the attempt to its owner. */
  reconcileService(root?: string): ServiceWake | null {
    return this.launch(root, () => this.needsService());
  }

  /**
   * Wake the service, the rank slices' one writer, to release a landing
   * protection its caller saw raised with no landing checking (the machine
   * line, live-admission.ts). The service decides: a drain that finds work
   * lands it, raised; one that finds none releases at its idle point
   * (service.ts). Whether to start is decided on the service's own state
   * under the launch lock, like any start: while it runs, or another launcher
   * holds the attempt, this starts nothing, and it never writes a slice.
   * Each wake is recorded (release-wake.ts's `lastReleaseWake`).
   */
  wakeToRelease(by: ReleaseWake["by"], root?: string): ServiceWake | null {
    const wake = this.launch(root, () => true);
    const outcome = wake === null ? "another launcher holds the attempt" : `${wake.state}: ${wake.message}`;
    try {
      const path = this.path(RELEASE_WAKE_FILE);
      this.effects.record(path, { version: 1, at: this.effects.now(), by, outcome } satisfies ReleaseWake, path);
    } catch { /* the wake stands; only its record is missing */ }
    return wake;
  }

  private launch(root: string | undefined, needed: () => boolean): ServiceWake | null {
    const receiptPath = this.path("service-start.json"), lockPath = this.path("service-launch.lock");
    const running: ServiceWake = { state: "ready", message: "running" };
    try {
      if (serviceRunning(this.home)) {
        if (!this.startReceipt()?.failure) return running;
      } else if (!needed()) return null;
      const lock = lockFileSync(lockPath, receiptPath, fileLockDeadline());
      if (!lock) return null;
      try {
        const previous = this.startReceipt(), failure = previous?.failure;
        if (serviceRunning(this.home)) {
          if (failure) this.effects.record(receiptPath, { version: 1, failure: null } satisfies StartReceipt, receiptPath);
          return running;
        }
        if (!needed()) return null;
        const observedAt = this.effects.now();
        if (failure && observedAt >= failure.at && observedAt < failure.retryAt)
          return { state: "failed", message: describeStartFailure(failure) };
        const started = startService(() => root ?? sharedCheckout(), this.home, previous?.detached);
        if (started.state === "ready") {
          this.effects.record(receiptPath, { version: 1, failure: null, ...(started.detached && { detached: started.detached }) } satisfies StartReceipt, receiptPath);
          return { state: "ready", message: started.message };
        }
        return { state: "failed", message: describeStartFailure(this.recordStartFailure(started.message,
          failure ? Math.min(MAX_START_RETRY_MS, 2 * failure.delayMs) : FIRST_START_RETRY_MS)) };
      } finally { lock.release(); }
    } catch (error) {
      // Reconciliation is separate from the durable queue placement.
      return { state: "failed", message: `could not reconcile ${SERVICE_UNIT}: ${error instanceof Error ? error.message : String(error)}` };
    }
  }
}

/** Report the queue's withdrawal effect through the command's exit status. */
export function withdrawChange(queue:Queue,id:string,report:(line:string)=>void):number {
  const done=queue.withdraw(id);
  for (const { sha, message } of queue.endFollowers()) report(`${sha.slice(0, 12)} ${message}`);
  report(done === "unknown" ? `no queued, checked or held change is ${id}`
    : done === "requested" ? `${id}: cancellation requested; withdrawn only after its owned work drains, held if the drain cannot be proved`
    : done === "too-late" ? `${id}: too late to withdraw; publication has started`
    : `${id} withdrawn`);
  return done === "unknown" || done === "too-late" ? 1 : 0;
}

// ---------------------------------------------------------------------------
// Joining the queue: what an agent's `check.ts <commit>` and the full check's
// revert call.
// ---------------------------------------------------------------------------

/** The landing check's state on this machine: its queue and answers, its runs (kept three days), its tree and target. */
export const SERVICE_UNIT = "nts-landing-check";

/** Whether a service holds the queue now. */
export function serviceRunning(home = LANDING_HOME): boolean {
  return holder(join(home, "serve.lock")) !== null;
}

/**
 * The systemd-run arguments of the service's unit. Its work is the last a
 * machine out of memory kills (OOM_SCORE), and the first a contended CPU
 * serves: in the landing's own slice (RANK_SLICES), at the landing's CPU
 * weight (CPU_WEIGHT), its build and runner with it.
 */
export function serviceArgs(root: string, env: NodeJS.ProcessEnv = process.env): string[] {
  return ["--user", `--unit=${SERVICE_UNIT}`, "--collect", "--quiet", "-p", "LimitCORE=0", "-p", `OOMScoreAdjust=${OOM_SCORE.landing}`,
    `--slice=${RANK_SLICES.landing}`, "-p", `CPUWeight=${CPU_WEIGHT.landing}`,
    `--working-directory=${root}`, ...systemdEnvironment(env), process.execPath, join(root, "tooling/landing/check.ts"), "serve"];
}

type ServiceStart =
  | { state: "ready"; message: string; detached?: StartReceipt["detached"] }
  | { state: "failed"; message: string };

function startService(sharedRoot: () => string, home: string, detached: StartReceipt["detached"]): ServiceStart {
  const failed = (reason: string): ServiceStart => ({ state: "failed", message: `could not start ${SERVICE_UNIT}: ${reason}` });
  try {
    if (detached && processIdentity(detached.pid) === detached.identity) return { state: "ready", message: "starting", detached };
    const version = spawnSync("systemd-run", ["--version"], { encoding: "utf8", timeout: INFRASTRUCTURE_PROBE_BOUND_MS });
    if (version.status === 0) {
      const unit = userManager("systemctl", ["show", "--property=ActiveState", "--value", `${SERVICE_UNIT}.service`], {
        phase: "tooling-setup", timeoutMs: INFRASTRUCTURE_PROBE_BOUND_MS,
      });
      if (unit.status !== 0) return failed(userManagerFailure(unit));
      const active = unit.stdout.trim();
      if (["active", "activating", "reloading", "refreshing", "deactivating"].includes(active)) return { state: "ready", message: active === "active" ? "running" : "starting" };
      if (active !== "inactive" && active !== "failed") return failed(`unknown systemd ActiveState ${JSON.stringify(active)}`);
      const args = serviceArgs(sharedRoot()).slice(1);
      if (serviceRunning(home)) return { state: "ready", message: "running" };
      // The manager's fixed unit name also fences starts by older clients.
      const r = transientUnit(args, { timeout: INFRASTRUCTURE_PROBE_BOUND_MS });
      if (r.status === 0) return { state: "ready", message: `started ${SERVICE_UNIT}` };
      if (/already (exists|loaded)/.test(r.stderr)) return { state: "ready", message: "starting" };
      return failed(userManagerFailure({ ...r, retried: false }));
    }
    if ((version.error as NodeJS.ErrnoException | undefined)?.code !== "ENOENT") {
      return failed(userManagerFailure({ ...version, stderr: version.stderr ?? "", retried: false }));
    }
    const root = sharedRoot();
    if (serviceRunning(home)) return { state: "ready", message: "running" };
    const log = openSync(join(home, "serve.log"), "a");
    try {
      const child = spawn(process.execPath, [join(root, "tooling/landing/check.ts"), "serve"], {
        cwd: root, detached: true, stdio: ["ignore", log, log],
      });
      child.once("error", error => console.error(`could not start ${SERVICE_UNIT}: ${error.message}`));
      child.unref();
      if (child.pid === undefined) return failed(`detached process could not be spawned; see ${join(home, "serve.log")}`);
      const identity = processIdentity(child.pid);
      return identity
        ? { state: "ready", message: `started process ${child.pid}`, detached: { pid: child.pid, identity } }
        : failed(`detached process ${child.pid} exited; see ${join(home, "serve.log")}`);
    } finally { closeSync(log); }
  } catch (error) {
    return failed(error instanceof Error ? error.message : String(error));
  }
}

/**
 * Queue `commit` to land, and make sure a service drains the queue. The full
 * check submits a revert with `first`, ahead of every change waiting.
 */
export function submit(commit: string, options: Placement & { root?: string; home?: string } = {}): Submission<Entry> {
  const root = options.root ?? sharedCheckout(), home = options.home ?? LANDING_HOME;
  const sha = revParse({ root }, commit);
  const queue = new Queue(home);
  const entry = queue.submit(sha, { branch: options.branch ?? null, tree: options.tree ?? null, first: options.first, by: options.by ?? (options.first ? "full-check" : "agent"), note: options.note, alone: options.alone, issue: options.issue,
    after: options.after === undefined ? undefined : revParse({ root }, options.after), same: !options.first });
  return { entry, service: queue.reconcileService(root) };
}
