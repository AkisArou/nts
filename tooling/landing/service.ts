import {gitArguments} from "../gate/git-arguments/main.ts";
import {rebuildIndexArguments} from "../gate/worktree-index.ts";
import {withStateWrite} from '../gate/state-file.ts';
// The landing service: the queue drained one landing at a time, against the
// newest main (docs/workflow.md, "Landing: the landing check").
//
// A landing takes the changes waiting when it starts, in queue order, up to
// `Config.together`:
//
//   1. stack them: rebase the first onto main and each next one onto the one
//      before it. A conflict with main refuses a change, naming the files; one
//      that only conflicts with a change ahead of it goes back to its place,
//      and the landing ends before it. A change from issue N's branch that
//      does not name the issue says "Fixes #N" (tooling/tasks/links.ts), so
//      the issue closes when main reaches it;
//   2. select the landing steps of the whole stack (selection.ts over
//      owed-range.ts's answer);
//   3. run them once in the landing tree (run.ts). Red refuses the change at
//      fault with the failing steps and the run's directory (attribution.ts
//      finds it among several), and the others go back to their places: a
//      stack without it is another combination, checked whole before it lands.
//      An unfinished measurement holds every change;
//   4. move main to the top of the stack, by compare-and-swap; if main moved
//      meanwhile, stack and check them again on the new main;
//   5. push main, and for each change give the task's pool tree back at the
//      new main, delete the task's branch here and on the remote, and answer
//      with its own range. A tree something still uses, or with work left in
//      it, stays on its branch, and the pool's next upkeep resets it once
//      neither holds (pool.ts's release);
//   6. between runs, evict the target's incremental state that the last
//      builds did not use, under cargo's own profile locks
//      (gate/incremental-retention.ts).
//
// One service drains at a time (the owner lock); a crash puts the changes it
// was checking back in their places, or, when main already moved to them,
// finishes their landing. Runs older than three days are deleted: the logs are the
// evidence, and they are kept that long.
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, readdirSync, statSync } from "node:fs";
import { cpus } from "node:os";
import { basename, join, resolve } from "node:path";
import { setImmediate as yieldToSignals } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { advanceMain, changedPaths, commitMessage, deleteBranch, hasCommit, hasInventoryWriters, isAncestor, landingReplay, pushedMain, pushMain, revParse, treeOf, type BranchOutcome, type Git, type Pushed } from "./git.ts";
import { acquire } from "./lock.ts";
import { Pool, POOL_HOME, linkInputs, presenceUpkeepLines } from "./pool.ts";
import { membersOf, Queue, readLandedSpan, UnreadableWaitingSubmissionError, type Entry, type Member, type Result } from "./queue.ts";
import { createWithdrawalWatch, LandingWithdrawals, WithdrawalRequested, type WithdrawalWatch } from './withdrawal-watch.ts';
import { failedStep, firstRedPrefix, rerunSteps, rerunVerdict, type Rerun } from "./attribution.ts";
import {landingLayout} from './layout.ts';
import { RunLifetime, cancelReason, certifyDrain, recoverLandingCancellation,removeRun, runLanding, type Ran, type RunOptions, type StepResult } from "./run.ts";
import { certifyCandidateGroups, recordedCommandAsync } from "./candidate-environment.ts";
import { landingCeiling } from "../gate/step-bound.ts";
import { closeSelection, holdSelection } from "./selection-memory.ts";
import { admitJob, type JobAdmission } from "../gate/job-admission.ts";
import { PRIORITY_ENV } from "../gate/ranks.ts";
import { FIXED_AMBIENT, hostEnvironment } from "../gate/host-environment.ts";
import { landingProtection, lineDir } from "../gate/live-admission.ts";
import { ensureRankSlices } from "../gate/rank-slices.ts";
import { DOCTEST_PREPARATION, landingCpuMeasure, costKey, deferredSteps, landingSteps, machineBudget, readLandingCosts, type ChangeKind, type Selection } from "./selection.ts";
import { durableBytes, durableRecord } from "../gate/durable-record.ts";
import { selectionInfrastructure } from "../gate/owed-range.ts";
import { linkTree } from "../inputs/linker.ts";
import { writeLandingVerdict } from "./verdict.ts";
import {reportRustRecordDecisions} from '../gate/rust-selector-decision.ts';
import {reportAbsent} from '../gate/candidate-workspace.ts';
import {DiskCapacity,type DiskReading,type PacedDisk} from '../gate/disk-capacity.ts';
import {setTimeout as pause} from 'node:timers/promises';
import {retainTarget} from '../gate/incremental-retention.ts';
import {hostObservations} from '../gate/host-observations.ts';
import {workspaceTestStep} from '../gate/test-profile.ts';
import { parseDiagnosticRecord } from "../gate/tooling-type-records.ts";
import type { InventoryPolicy } from "../gate/landing-inventory-output.ts";
import { runAsCommand } from "../differential/command-entry/main.ts";
import { assertInventoryPublication, keepCheckedDiagnostics, observeToolingTypes, ownedCulprit, prepareInventoryPolicy, publishInventories } from "./inventories.ts";
import type { RevertRange } from "../full-check/git.ts";

export const KEEP_DAYS = 3;
/** The most changes one landing checks together. */
export const TOGETHER = 4;
const LANDING_BUDGET_SECONDS = 600;
const inventoryObservations = "tooling-types-observations.json";
const inventoryRunPrefix = "inventory-revert-";
const observerGroups = (run: string) => join(run, "candidate-groups");
class InventoryObservationInterrupted extends Error {}

export type Selected = { selection: Selection; kind: ChangeKind; interop: string | null; doctests: string | null;rustRecords?:import('../gate/rust-selector-decision.ts').RustRecordDecisionAtRevision[];
  /** The tooling step's files and slow-list deferrals (selection.ts); absent, the whole suite. */
  tooling?: import('./selection.ts').ToolingScope;
  /** The Rust test targets the tests step runs, by root source; absent, every target. */
  rust?: string[];
  /** What the base's rules owe that the candidate's Cargo workspace no longer has (candidate-workspace.ts). */
  absent?: import('../gate/candidate-workspace.ts').AbsentFromCandidate };
export type Config = {
  home: string; root: string; remote: string | null; tree: string; target: string;
  pool: Pick<Pool, "release" | "migratePresence" | "cleanupLocalBranch"> & { capacity: Pick<DiskCapacity, "paced"> } | null;
  env?: NodeJS.ProcessEnv;
  effects?: ServiceEffects;
  /** The most changes one landing checks together; one, when absent. */
  together?: number;
  /** What a check of `tip` on `base` runs for the paths its changes touch. */
  select: (base: string, tip: string, paths: string[]) => Selected;
  /** Starts a selection in the machine's line at the landing's rank, before `select` (selection-memory.ts). */
  holdSelection: (tip: string, signal?: AbortSignal) => Promise<JobAdmission>;
  prepare: (tip: string) => void;
  runSteps: (options: RunOptions) => Promise<Ran>;
  watchWithdrawals:typeof createWithdrawalWatch;
  log: (line: string) => void;
  /** How often a queue held for disk reads statfs again (DISK_RECHECK_MS). */
  diskRecheckMs?: number;
  /** Between runs: keep the target's incremental state to what recent builds use (incremental-retention.ts). */
  retain?: () => void;
  /** Whether the service should stop after this landing, to run its own new code. */
  restartAfter?: (paths: string[]) => boolean;
};

const short = (sha: string) => sha.slice(0, 12);
/** A change to the landing check or the gate it drives: the service restarts to run the new code. */
export const ownCode = (paths: readonly string[]) => paths.some(path => /^tooling\/(landing|gate)\//.test(path));

/** The drain owns decision and publication order. These are its effects. */
export type ServiceEffects = {
  git: {
    revParse: typeof revParse; isAncestor: typeof isAncestor; hasCommit: typeof hasCommit;
    replay: typeof landingReplay; changedPaths: typeof changedPaths; treeOf: typeof treeOf;
    advance: typeof advanceMain; push: typeof pushMain; pushed: typeof pushedMain;
    deleteBranch: typeof deleteBranch; commits(config: Config, base: string, tip: string): string[];
  };
  queue: (home: string) => Queue;
  lock(home: string): { release(): void } | null;
  disk(config: Config): PacedDisk;
  wallNow(): number;
  waitForDisk(ms: number): Promise<void>;
  closeRecovered: typeof recoverLandingCancellation;
  recordCosts: typeof recordCosts;
  verdict: typeof writeLandingVerdict;
  inventories?: { policy: typeof prepareInventoryPolicy; publish: typeof publishInventories; assert: typeof assertInventoryPublication };
  prune: typeof prune;
  /**
   * Gives the rank slices their kernel properties for a landing protection:
   * the p90 while a landing runs, zero while none does (rank-slices.ts's
   * ensureRankSlices). The service is their one writer: it runs main's code.
   */
  slices: (landingProtectionBytes: number) => string[];
  /** The protection a landing gets now: the p90 the line's log holds (live-admission.ts's landingProtection). */
  landingProtection(config: Config): number;
};
const liveServiceEffects: ServiceEffects = {
  git: {
    revParse, isAncestor, hasCommit, replay: landingReplay, changedPaths, treeOf,
    advance: advanceMain, push: pushMain, pushed: pushedMain, deleteBranch,
    commits: (config, base, tip) => spawnSync("git",gitArguments(["rev-list","--reverse",`${base}..${tip}`]),
      {cwd:config.root,env:config.env??process.env,encoding:"utf8"}).stdout.split("\n").filter(Boolean),
  },
  queue: home => new Queue(home),
  lock(home) {
    mkdirSync(home, { recursive: true });
    return acquire(join(home, "serve.lock"));
  },
  disk: config => (config.pool?.capacity??new DiskCapacity({env:config.env,pool:null})).paced(config.target),
  wallNow: Date.now,
  waitForDisk: ms => pause(ms),
  closeRecovered: recoverLandingCancellation,
  recordCosts,
  verdict: writeLandingVerdict,
  inventories: { policy: prepareInventoryPolicy, publish: publishInventories, assert: assertInventoryPublication },
  prune,
  slices: ensureRankSlices,
  landingProtection: config => landingProtection(lineDir(config.env ?? process.env)),
};
const effectsOf = (config: Config) => config.effects ?? liveServiceEffects;

/**
 * The landing's kernel protection lives exactly as long as a landing can run
 * (rank-slices.ts). `protectLanding` raises it to the p90 the line's log holds
 * now, before the landing's first job: when an entry is taken, and before an
 * interrupted landing is recovered. A raise that fails is loud: it is kept on
 * the checking entry, so `check.ts status` shows it while the check runs and
 * its answer carries it (queue.ts). `releaseLanding` lowers it to zero only
 * where no landing runs: at the idle point, before waiting for the disk, and
 * on any other way out of the drain with nothing checking. A drain that
 * returns with a checking entry (held, interrupted) keeps it raised.
 */
function protectLanding(config: Config, queue: Queue): void {
  try {
    const effects = effectsOf(config), changed = effects.slices(effects.landingProtection(config));
    if (changed.length) config.log(`rank slices set: ${changed.join(" ")} (landing protected)`);
  } catch (error) {
    const reason = error instanceof Error ? error.message : String(error);
    config.log(`LANDING UNPROTECTED: could not set all rank slice properties: ${reason}`);
    if (queue.checking()) queue.update({ unprotected: reason });
  }
}

function releaseLanding(config: Config): string | null {
  try {
    const changed = effectsOf(config).slices(0);
    if (changed.length) config.log(`rank slices set: ${changed.join(" ")} (no landing runs; protection released)`);
    return null;
  } catch (error) {
    const reason = `the landing's protection could not be released: ${error instanceof Error ? error.message : String(error)}`;
    config.log(reason);
    return reason;
  }
}

export type Drained = { state: "drained" | "busy" | "restart" | "held"; answered: Result[] };
export async function drain(config: Config): Promise<Drained> {
  const effects = effectsOf(config);
  const lock = effects.lock(config.home);
  if (!lock) return { state: "busy", answered: [] };
  const queue = effects.queue(config.home);
  const answered: Result[] = [];
  let withdrawals:WithdrawalWatch|undefined;
  let currentHold:string|undefined;
  // Whether this drain already released the landing's protection at its idle point.
  let released=false;
  const reportHold=(reason?:string,error?:Error)=>{
    if(reason!==undefined)currentHold=reason;
    const current=queue.checking();
    const fault=error??withdrawals?.error;
    const message=fault?`service held: withdrawal watcher failed: ${fault.message}; restart nts-landing-check${currentHold?`; current check held: ${currentHold}`:''}`:currentHold!;
    queue.setStatus({state:'held',...(current?{id:current.id,sha:current.sha,...(current.run?{run:current.run}:{})}:{}),message});config.log(message);
  };
  try {
    // A broken watch refuses service startup before any queued entry is taken.
    const watcherFailed=(error:Error)=>reportHold(undefined,error);
    try{withdrawals=config.watchWithdrawals(queue,watcherFailed);}
    catch(error){watcherFailed(error as Error);throw error;}
    if (queue.checking()) protectLanding(config, queue);
    const recovered = await recoverInterruptedLanding(config, queue, withdrawals, reportHold);
    answered.push(...recovered);
    const kept = recovered.find(result => result.state === "held");
    if (kept && queue.checking()) {
      reportHold(kept.message);
      return { state: "held", answered };
    }
    pushIfBehind(config);
    const disk=effectsOf(config).disk(config);
    for (;;) {
      if(withdrawals.error){watcherFailed(withdrawals.error);return {state:'held',answered};}
      for(const held of queue.held())if(queue.result(held.id)?.diskHold&&queue.withdrawRequested(held.id)){
        if(queue.withdraw(held.id)==='withdrawn'){const result=queue.result(held.id)!;answered.push(result);config.log(`WITHDRAWN ${held.id}: ${result.message}`);}
      }
      // A change whose selection builds is set aside while the target's
      // filesystem is below its floor (selectAndRun); every other change
      // passes it. The set-aside ones return at their original arrival once
      // statfs admits again, read at most every diskRecheckMs, reclaiming at
      // most every RECLAIM_AGAIN_MS (DiskCapacity.paced).
      const diskHeld=queue.held().filter(held=>queue.result(held.id)?.diskHold&&!queue.withdrawRequested(held.id));
      const reading=diskHeld.length?disk.read().reading:undefined;
      if(reading?.admitted)for(const held of diskHeld){
        const answer=queue.result(held.id)!;
        if(typeof answer.answerNonce!=='string'||!answer.answerNonce)throw Error('disk-held answer has no unique identity: '+held.id);
        if(queue.retryDiskReady(held.id,answer.answerNonce))config.log(`disk admits: ${held.id} returns at its original queue arrival`);
      }
      const entry=queue.take();
      if(!entry){
        if(reading&&!reading.admitted){
          queue.setStatus({state:'held',id:diskHeld[0]!.id,sha:diskHeld[0]!.sha,message:`waiting for disk: ${diskHeld.map(held=>held.id).join(' ')}: ${describeReading(reading)}; automatic retry at original arrival; nothing is held`});
          // No landing runs while the disk is below its floor; the retried entry is raised again when taken.
          if(!queue.checking())releaseLanding(config);
          await effects.waitForDisk(config.diskRecheckMs??DISK_RECHECK_MS);continue;
        }
        break;
      }
      currentHold=undefined;
      protectLanding(config, queue);
      const cancellation=new LandingWithdrawals(withdrawals,reportHold);
      cancellation.add(entry.id);
      let results: Result[];
      try { results = await land(config, queue, cancellation, disk); }
      catch (error) {
        if (error instanceof InventoryObservationInterrupted) return { state: "drained", answered };
        if (error instanceof UnreadableWaitingSubmissionError || !queue.checking()) throw error;
        results = unfinished(config, queue, error);
      }
      finally{cancellation.close();currentHold=undefined;}
      answered.push(...results);
      for (const result of results) config.log(`${result.state.toUpperCase()} ${short(result.sha)}: ${result.message}`);
      const held = results.find(result => result.state === "held");
      if (held && queue.checking()?.inventoryPublication) {
        reportHold(held.message);
        return { state: "held", answered };
      }
      // Between runs, still under the drain lock every landing build runs in.
      // Retention never decides a landing: a failure is a log line.
      try { config.retain?.(); } catch (error) { config.log(`incremental retention failed: ${String(error)}; ${short(entry.sha)}'s answer stands`); }
      if (results.some(result => result.state === "landed" && result.base && result.tip && config.restartAfter?.(effects.git.changedPaths(git(config), result.base, result.tip)))) {
        queue.setStatus({ state: "idle", message: "restarting to run the code that just landed" });
        return { state: "restart", answered };
      }
    }
    pushIfBehind(config);
    effects.prune(join(config.home, "runs"), KEEP_DAYS);
    const unreleased = queue.checking() ? null : releaseLanding(config);
    released = true;
    queue.setStatus({ state: "idle", ...(unreleased ? { message: unreleased } : {}) });
    return { state: "drained", answered };
  } catch (error) {
    if (!(error instanceof UnreadableWaitingSubmissionError)) throw error;
    // Keep the checking owner so recovery can finish the withdrawal after repair.
    reportHold(`service held: ${error.message}; restore the original bytes at that path, then restart nts-landing-check`);
    return { state: "held", answered };
  } finally {
    // Every other way out (held, restart, an error) keeps the protection only for a checking entry.
    try { if (!released && !queue.checking()) releaseLanding(config); }
    catch (error) { config.log(`the landing's protection was not settled: ${error instanceof Error ? error.message : String(error)}`); }
    withdrawals?.close();lock.release();
  }
}

/** A statfs reading in words. */
const describeReading=(reading:DiskReading)=>`${(reading.freeBytes/2**30).toFixed(1)} GiB free on ${reading.mount}, below its ${(reading.floorBytes/2**30).toFixed(1)} GiB floor`;
/** How often a queue held for disk reads statfs again. */
export const DISK_RECHECK_MS=30_000;

const git = (config: Config): Git => ({ root: config.root, env: config.env });

/** Answer every change of the landing alike, each with its own range. */
function answerEach(queue: Queue, members: readonly Member[], result: Parameters<Queue["answer"]>[1], options?: Parameters<Queue["answer"]>[2]): Result[] {
  const batch = members.length > 1 ? { batch: members.map(member => member.id) } : {};
  return members.map(member => queue.answer(member, { ...result, ...batch, ...(member.base ? { base: member.base } : {}), ...(member.tip ? { tip: member.tip } : {}) }, options));
}

function recoveredPublication(config: Config, queue: Queue): Result[] | undefined {
  const checking = queue.checking()!;
  if (!checking.inventoryPublication) return undefined;
  try {
    if (checking.inventoryPublication.tip !== checking.tip) throw Error("its publication does not name the recorded tip");
    (effectsOf(config).inventories?.assert ?? assertInventoryPublication)(git(config), checking.inventoryPublication);
  } catch (error) {
    return answerEach(queue, membersOf(checking), { state: "held", run: checking.run,
      message: `held: cannot certify recovered inventory publication: ${(error as Error).message}` }, { retainChecking: true });
  }
  return undefined;
}

/** Whether main already moved to the landing being checked; its changes then only need finishing. */
function finishRecorded(config: Config, queue: Queue, log?: string): Result[] | null {
  const checking = queue.checking()!, { git: effects } = effectsOf(config);
  if (checking.phase !== "landing" || !checking.base || !checking.tip ||
      !effects.isAncestor(git(config), checking.tip, effects.revParse(git(config), "refs/heads/main"))) return null;
  const invalid = recoveredPublication(config, queue);
  if (invalid) return invalid;
  if (log) config.log(log);
  return finishTogether(config, queue, membersOf(checking), null, null);
}

/** The changes the service was checking when it stopped: landed already, or checked again from their places. */
export async function recoverInterruptedLanding(config: Config, queue: Queue,withdrawals:WithdrawalWatch,reportHold:(reason:string)=>void): Promise<Result[]> {
  const checking = queue.checking();
  if (!checking) return [];
  const members = membersOf(checking), names = members.map(member => short(member.sha)).join(" ");
  const landed = finishRecorded(config, queue, `${names} landed before the service stopped; finishing it`);
  if (landed) return landed;
  const observation = checking.run && basename(checking.run).startsWith(inventoryRunPrefix) ? checking.run : undefined;
  if (observation) {
    try { certifyCandidateGroups(observerGroups(observation)); }
    catch (error) {
      return answerEach(queue, members, { state: "held", run: observation,
        message: `held: cannot certify recovered tooling-types observation: ${String(error)}; logs ${observation}` }, { retainChecking: true });
    }
  }
  const asked = members.filter(member => queue.withdrawRequested(member.id));
  if(asked.length){
    const cancellation=new LandingWithdrawals(withdrawals,reportHold);
    try{
      for(const member of asked)cancellation.add(member.id);
      if(checking.run&&!observation)await effectsOf(config).closeRecovered({tree:config.tree,target:config.target,run:checking.run,commit:checking.tip??checking.sha,steps:[],env:config.env,
        drainRetry:cancellation.waitForRetry,cancellationHold:reason=>retainCancellation(config,queue,checking.run!,reason,reportHold)});
      return settleWithdrawals(config,queue,{message:'withdrawn after restart: its recorded groups and gate root are certified empty',...(checking.run?{run:checking.run}:{})});
    }finally{cancellation.close();}
  }
  config.log(`${names} was being checked when the service stopped; checking it again`);
  queue.requeue();
  return [];
}

/** A cancelled run whose drain is not proved keeps its changes: the withdrawn ones are answered held, or every one when none asked. */
function retainCancellation(config:Config,queue:Queue,run:string,reason:string,reportHold?:((reason:string)=>void)):void{
  const members=queue.members(),asked=members.filter(member=>queue.withdrawRequested(member.id)),held=asked.length?asked:members;
  const message=`service held: cancellation of ${held.map(member=>member.id).join(' ')} could not prove its drain: ${reason}; run ${run}; retry certification with node tooling/landing/check.ts withdraw ${held[0]!.id}`;
  answerEach(queue,held,{state:'held',run,message},{retainChecking:true});
  if(reportHold)reportHold(message);
  else{queue.setStatus({state:'held',id:members[0]!.id,sha:members[0]!.sha,run,message});config.log(message);}
}

/**
 * The withdrawn changes of a landing whose run has drained are answered. What
 * ran was the whole stack, and no other combination was checked, so the
 * others go back to their places and are checked again without them.
 */
function settleWithdrawals(config: Config, queue: Queue, result: Pick<Result, "message"> & Partial<Result>): Result[] {
  const members = queue.members(), asked = members.filter(member => queue.withdrawRequested(member.id));
  // A lone change's answer never depends on reading its marker again; of several, only a marker says which.
  const withdrawn = asked.length || members.length > 1 ? asked : members;
  const answers = withdrawn.flatMap(member => answerEach(queue, [member], { ...result, state: "withdrawn" }));
  putBack(config, queue, `${withdrawn.map(member => member.id).join(" ") || "no change of it"} was withdrawn`);
  return answers;
}

/** Return what is left of the landing to the queue; `alone` says why each then lands by itself. */
function putBack(config: Config, queue: Queue, why: string, options?: Parameters<Queue["requeue"]>[0]): void {
  const again = queue.requeue(options);
  if (again.length) config.log(`${again.map(entry => short(entry.sha)).join(" ")} back in the queue${options?.alone ? ", to land one at a time" : ""}: ${why}`);
}

/**
 * A check that threw: its changes landed if main already moved to them, and
 * are held for a person otherwise. Only a step seen to fail refuses a change;
 * a landing that cannot be checked never stops the queue behind it.
 */
function unfinished(config: Config, queue: Queue, error: unknown): Result[] {
  const checking = queue.checking()!;
  config.log(`checking ${short(checking.sha)} failed: ${String(error)}`);
  return finishRecorded(config, queue) ?? answerEach(queue, membersOf(checking), { state: "held",
    message: `held: the check could not finish: ${(error as Error)?.message ?? String(error)}`, ...(checking.run ? { run: checking.run } : {}) });
}

function pushIfBehind(config: Config): void {
  if (!config.remote || effectsOf(config).git.pushed(git(config), config.remote)) return;
  const pushed = effectsOf(config).git.push(git(config), config.remote);
  config.log(pushed.ok ? `pushed main to ${config.remote}` : `main is not on ${config.remote}: ${pushed.reason}`);
}

/** A change on the stack, and the paths it touches there. */
type Stacked = Member & { base: string; tip: string; paths: string[] };
type Stack = { base: string; tip: string; members: Stacked[] };
/** Every path the changes touch, one's undoing of another's included: what their check is chosen from. */
const pathsOf = (members: readonly Stacked[]) => [...new Set(members.flatMap(member => member.paths))].sort();

/**
 * Put the landing's changes on the newest main, each on the one before it, and
 * take more from the queue while there is room. The landing ends at the first
 * change that cannot join, never past it, so no change overtakes another. One
 * that does not rebase onto main itself is answered; one that only fails on
 * the changes ahead of it waits in its place. Null when nothing is left to check.
 */
function stackChanges(config: Config, queue: Queue, cancellation: LandingWithdrawals, disk: PacedDisk, answers: Result[]): Stack | null {
  const g = git(config), effects = effectsOf(config).git;
  const base = effects.revParse(g, "refs/heads/main");
  // Below the disk's floor a change that builds is set aside alone, so nothing waits beside it.
  const room = (config.together ?? 1) > 1 && disk.read().reading.admitted ? config.together! : 1;
  const own = queue.members(), members: Stacked[] = [];
  let tip = base;
  const waits = (entry: Member, why: string) => {
    const back = [entry, ...own.splice(0)];
    for (const member of back) cancellation.drop(member.id);
    putBack(config, queue, `${short(entry.sha)} ${why}`, { ids: back.map(member => member.id) });
  };
  for (;;) {
    const joined = own.length ? undefined : members.length && members.length < room ? queue.join() : null;
    const entry = joined === undefined ? own.shift()! : joined;
    if (!entry) break;
    cancellation.add(entry.id);
    const known = effects.hasCommit(g, entry.sha);
    if (queue.withdrawRequested(entry.id)) {
      answers.push(...settleWithdrawals(config, queue, { message: "withdrawn before its check started" }));
      return null;
    }
    const answer = (result: Parameters<Queue["answer"]>[1]) => { cancellation.drop(entry.id); answers.push(queue.answer(entry, result)); };
    if (!known) { answer({ state: "refused", message: `${short(entry.sha)} is not a commit in ${config.root}` }); continue; }
    queue.setStatus({ state: "checking", id: queue.checking()!.id, sha: queue.checking()!.sha, message: `rebasing ${members.length ? `${short(entry.sha)} ` : ""}onto ${members.length ? "the changes ahead of it" : "main"} ${short(tip)}` });
    let replay = effects.replay(g, tip, entry.sha, entry.branch, config.log);
    if (replay.state !== "check" && members.length) {
      const { message } = replay;
      replay = effects.replay(g, base, entry.sha, entry.branch, () => {});
      if (replay.state === "check") { waits(entry, `waits for the next landing: on the changes ahead of it, ${message}`); break; }
    }
    if (replay.state === "already") { cancellation.drop(entry.id); answers.push(finishLanding(config, queue, entry, base, base, null, null, replay.message)); continue; }
    if (replay.state !== "check") { answer({ state: replay.state, base, message: replay.message }); continue; }
    // A nomination alone leaves no commit of its own: its row is generated under its own message.
    if (members.length && replay.tip === tip) { waits(entry, "lands by itself: it leaves nothing of its own on the stack"); break; }
    queue.stack(entry.id, tip, replay.tip);
    members.push({ ...entry, base: tip, tip: replay.tip, paths: effects.changedPaths(g, tip, replay.tip) });
    if (replay.tip === base) { if (own.length) waits(own.shift()!, "waits for the change ahead of it"); break; }
    tip = replay.tip;
  }
  return members.length ? { base, tip, members } : null;
}

/** Land the changes `queue` is checking, with those that join them: the answers given, none when every one went back to the queue. */
async function land(config: Config, queue: Queue, cancellation: LandingWithdrawals, disk: PacedDisk): Promise<Result[]> {
  const g = git(config), effects = effectsOf(config), answers: Result[] = [];
  const answered = (results: Result[]) => [...answers, ...results];
  for (let round = 1; round <= 3; round++) {
    const stack = stackChanges(config, queue, cancellation, disk, answers);
    if (!stack) return answers;
    const { base, tip, members } = stack, lead = members[0]!, last = members.at(-1)!;
    if (members.length > 1) config.log(`${members.length} changes land together on main ${short(base)}: ${members.map(member => `${short(member.sha)} as ${short(member.tip)}`).join(", ")}`);
    const checked = await selectAndRun(config, queue, stack, cancellation, disk);
    if ("stop" in checked) {
      const { stop } = checked;
      if (stop.state === "withdrawn") return answered(settleWithdrawals(config, queue, stop));
      if (stop.state === "refused" && members.length > 1) {
        putBack(config, queue, stop.message, { alone: stop.message });
        return answers;
      }
      return answered(answerEach(queue, members, stop));
    }
    const { selected, steps, run, ran, culprit, censusRevertRange, legacyTypes } = checked;
    const facts = { run, landing: steps, deferred: deferredSteps(selected.selection),
      ...(selected.tooling?.deferred.length && deferredSteps(selected.selection).includes("tooling") ? { deferred_tests: selected.tooling.deferred } : {}), estimate_s: Math.round(selected.selection.estimate.seconds), wall_s: Math.round(ran.wall_s), pending: ran.pending, refresh: ran.refresh };
    if(ran.state==='cancelled')return answered(settleWithdrawals(config,queue,{...facts,message:'withdrawn: its owned commands, scopes and reservation have drained'}));
    if (ran.state === "red" && members.length > 1) return answered(await refuseFault(config, queue, stack, checked, cancellation));
    if (ran.state === "red") return answered(answerEach(queue, members, { state: "refused", ...facts, message: `red: ${ran.message}` }));
    if (ran.state === "held") return answered(answerEach(queue, members, { state: "held", ...facts, message: `held: ${ran.message}` }));
    let inventoryPublication: ReturnType<typeof publishInventories> | undefined;
    try {
      if (legacyTypes && !ran.steps.some(row => row.name === "tooling-types" && row.verdict === "PASS"))
        throw Error("the older tooling-types checker did not pass");
      inventoryPublication = legacyTypes ? keepCheckedDiagnostics(g, tip, base) :
        effects.inventories?.publish(g, tip, ran, tip === base ? commitMessage(g, lead.sha) : undefined);
    }
    catch (error) { return answered(answerEach(queue, members, { state: "held", ...facts, message: `held: ${(error as Error).message}; logs ${run}` })); }
    const published = inventoryPublication?.tip ?? tip;
    if (inventoryPublication && !pathsOf(members).length && published === tip)
      return answered(answerEach(queue, members, { state: "withdrawn", ...facts, message: "withdrawn: nothing left after replay; no inventory rows regenerated" }));
    if (inventoryPublication && culprit) {
      inventoryPublication.censusRevert = culprit;
      if (censusRevertRange) inventoryPublication.censusRevertRange = censusRevertRange;
    }
    // The published tip is the last change's: so is the evidence for its tree.
    try {
      const receipt = effects.verdict(config.home, {
        commit: published, tree: effects.git.treeOf(g, published), submission: last.sha, landing: last.id, base, selected, ran,
        toolingInventoryChanged: published !== tip,
      });
      if (!receipt) config.log(`landing verdict ${short(published)}: no portable contract; the core will execute its requested steps`);
    } catch (error) { config.log(`landing verdict ${short(published)} could not be recorded: ${String(error)}`); }
    const publication=queue.publish(lead.id,()=>{
      queue.setStatus({ state: "landing", id: lead.id, sha: lead.sha, run, message: `main ${short(base)} -> ${short(published)}` });
      return effects.git.advance(g,base,published);
    }, inventoryPublication);
    if(publication.withdrawn)return answered(settleWithdrawals(config,queue,{...facts,message:'withdrawn after its check drained, before main advanced'}));
    const advanced=publication.result;
    if (!advanced.ok && "moved" in advanced) { config.log(`main moved to ${short(advanced.moved)} during the check; checking ${members.map(member => short(member.sha)).join(" ")} again on it`); continue; }
    if (!advanced.ok) return answered(answerEach(queue, members, { state: "held", ...facts, message: `held: green, but ${advanced.blocked}` }));
    last.tip = published;
    return answered(finishTogether(config, queue, members, selected.selection, ran));
  }
  return answered(answerEach(queue, queue.members(), { state: "held", message: "main moved under three checks of it in a row" }));
}

type Checked = { selected: Selected; steps: string[]; run: string; ran: Ran; culprit?: string; censusRevertRange?: RevertRange; legacyTypes: boolean; inventoryPolicy?: InventoryPolicy };
/** Why a landing stopped before a verdict, for each of its changes. */
type Stop = Pick<Result, "state" | "message" | "run" | "diskHold">;
type Cancellation = { signal: AbortSignal; waitForRetry: () => Promise<void>; hold: (reason: string) => void };

type Fault = { found: Stacked; ran: Ran; selected: Selected } | { none: string } | { withdrawn: string };

/**
 * The change a red landing of several is refused for. The failed step runs
 * again on the stack's prefixes to find the first red one, then on that
 * change alone on main: only a red there is its fault. Each rerun is what the
 * landing of those changes would run of the step. A change that is green
 * alone, or does not rebase alone, met another one; a rerun that did not
 * finish says nothing.
 */
async function findFault(config: Config, queue: Queue, { base, members }: Stack, { ran, inventoryPolicy, legacyTypes }: Checked, cancellation: LandingWithdrawals): Promise<Fault> {
  const g = git(config), effects = effectsOf(config), step = failedStep(ran), lead = members[0]!;
  if (!step) return { none: "its run names no failed step" };
  let withdrawn: string | undefined, solo: { found: Stacked; ran: Ran; selected: Selected } | undefined;
  const check = async (tip: string, paths: string[], what: string): Promise<{ verdict: Rerun; ran?: Ran; selected?: Selected }> => {
    let run = ran.run;
    try {
      const selected = await selecting(config, tip, cancellation.signal, () => config.select(base, tip, paths)), steps = landingSteps(selected.selection);
      if (!steps.includes(step)) { config.log(`${what} owes no ${step}`); return { verdict: "green" }; }
      run = join(config.home, "runs", `culprit-${short(tip)}-${effects.wallNow()}`);
      queue.update({ run });
      queue.setStatus({ state: "checking", id: lead.id, sha: lead.sha, run, message: `${step} was red; running it again on ${what}` });
      config.prepare(tip);
      const again = await runChecks(config, queue, { base, tip, run, steps: rerunSteps(steps, step), selected, inventoryPolicy: legacyTypes || !inventoryPolicy ? undefined : { ...inventoryPolicy, emit: false }, cancellation });
      if (again.state === "cancelled") withdrawn = run;
      config.log(`${step} on ${what}, ${short(tip)}: ${rerunVerdict(again, step)}; logs ${run}`);
      return { verdict: rerunVerdict(again, step), ran: again, selected };
    } catch (error) {
      if (cancellation.signal.aborted) withdrawn = run;
      else config.log(`${step} could not run again on ${what}: ${String(error)}`);
      return { verdict: "unknown" };
    }
  };
  const alone = async (member: Stacked): Promise<Rerun> => {
    const replay = effects.git.replay(g, base, member.sha, member.branch, () => {});
    if (replay.state !== "check") return "unknown";
    const { verdict, ran, selected } = await check(replay.tip, effects.git.changedPaths(g, base, replay.tip), `${short(member.sha)} by itself`);
    solo = verdict === "red" ? { found: { ...member, base, tip: replay.tip }, ran: ran!, selected: selected! } : undefined;
    return verdict;
  };
  const at = await firstRedPrefix(members.length, async prefix => prefix === 1 ? alone(lead)
    : (await check(members[prefix - 1]!.tip, pathsOf(members.slice(0, prefix)), `the first ${prefix} of ${members.length} changes`)).verdict);
  if (at !== null && at > 1 && withdrawn === undefined) await alone(members[at - 1]!);
  if (withdrawn !== undefined) return { withdrawn };
  if (at === null) return { none: `a rerun of ${step} did not finish` };
  return solo ?? { none: `${step} is not red on ${short(members[at - 1]!.sha)} by itself` };
}

/** Answer a red landing of several changes: the one at fault is refused, and the others go back to be checked without it; when none is, each lands by itself next. */
async function refuseFault(config: Config, queue: Queue, stack: Stack, checked: Checked, cancellation: LandingWithdrawals): Promise<Result[]> {
  const { members } = stack, red = checked.ran;
  config.log(`red on ${members.length} changes together: ${red.message}`);
  const fault = await findFault(config, queue, stack, checked, cancellation);
  if ("withdrawn" in fault) return settleWithdrawals(config, queue, { run: fault.withdrawn, message: "withdrawn: its owned commands, scopes and reservation have drained" });
  if ("none" in fault) {
    const why = `${failedStep(red) ?? "a step"} was red on ${members.length} changes together, and no one change is at fault: ${fault.none}; logs ${red.run}`;
    putBack(config, queue, why, { alone: why });
    return [];
  }
  const { found, ran, selected } = fault;
  const refused = queue.answer(found, { state: "refused", base: found.base, tip: found.tip, run: ran.run, batch: members.map(member => member.id),
    landing: ran.steps.map(row => row.name), deferred: deferredSteps(selected.selection), estimate_s: Math.round(selected.selection.estimate.seconds), wall_s: Math.round(ran.wall_s), pending: ran.pending, refresh: ran.refresh,
    message: `red: ${ran.message}; by itself on main ${short(found.base)}, after ${members.length} changes together were red in ${red.run}` });
  putBack(config, queue, `${short(found.sha)} was refused; the rest is checked without it`);
  return [refused];
}

/** Prepare each endpoint synchronously, then lend the checkout to the
 * read-only checker until its recorded group has drained. */
export async function observeInventories(config: Config, queue: Queue, entry: Entry, base: string, parent: string, culprit: string,
  cancellation?: Cancellation, tip = culprit) {
  const run = join(config.home, "runs", `${inventoryRunPrefix}${short(entry.sha)}-${effectsOf(config).wallNow()}`);
  const path = join(run, inventoryObservations);
  const launcher = config.env ?? process.env;
  const commandEnv = { ...hostEnvironment(launcher), ...FIXED_AMBIENT, TMPDIR: run };
  const admissionEnv = { ...launcher, CARGO_TARGET_DIR: config.target, [PRIORITY_ENV]: "landing" };
  const clock = hostObservations(launcher);
  const started = clock.now();
  const elapsed = () => (clock.now() - started) / 1000;
  const owner = { commit: base, node: process.version };
  const observation = `tooling-types revert observations for ${short(culprit)}${tip !== culprit ? ` through ${short(tip)}` : ""}`;
  const endpoints: { revision: string; wall_s: number; inventory: ReturnType<typeof parseDiagnosticRecord> }[] = [];
  const audit = () => ({ version: 1, owner, parent, culprit, ...(tip !== culprit ? { tip } : {}), wall_s: elapsed(), endpoints });
  const deadline = AbortSignal.timeout(LANDING_BUDGET_SECONDS * 1000);
  queue.update({ run });
  const lifetime = new RunLifetime(cancellation?.signal, "landing tooling-types observation drain");
  const signal = AbortSignal.any([deadline, lifetime.signal]);
  const budgetExceeded = () => Error(`observation exceeded the ${LANDING_BUDGET_SECONDS} s landing budget`);
  const recheck = () => {
    if (queue.withdrawRequested(entry.id)) throw new WithdrawalRequested(entry.id);
    if (deadline.aborted || elapsed() >= LANDING_BUDGET_SECONDS) throw budgetExceeded();
    signal.throwIfAborted();
  };
  let revision = parent;
  try {
    durableRecord(path, audit());
    const hold = await admitJob({ key: "landing-inventory-revert", what: observation },
      { env: admissionEnv, signal, report: line => config.log(line) });
    lifetime.move();
    const observe = async (endpoint: string) => {
      revision = endpoint;
      const start = elapsed();
      recheck();
      queue.setStatus({ state: "checking", id: entry.id, sha: entry.sha, run, message: `preparing tooling-types at ${short(revision)}` });
      config.prepare(revision);
      // Git and the linker have joined. Deliver any main-process-only signal
      // queued while preparation blocked the event loop, and read the marker
      // even if its filesystem watch callback has yet to run.
      await yieldToSignals();
      recheck();
      queue.setStatus({ state: "checking", id: entry.id, sha: entry.sha, run, message: `measuring tooling-types at ${short(revision)}` });
      const result = await recordedCommandAsync({ program: process.execPath,
        args: [fileURLToPath(import.meta.url), "--observe-tooling-types"], input: config.tree,
        options: { cwd: config.tree, env: { ...commandEnv, ...hold.env }, stdio: ["pipe", "pipe", "pipe"] },
      }, "tooling-types observation", { signal, stopSignal: "SIGKILL", retainDrain: true, groupDirectory: observerGroups(run),
        cancelled: () => config.log(`waiting to certify the stopped tooling-types observation at ${short(revision)}; logs ${run}`) });
      await certifyDrain({ drainRetry: cancellation?.waitForRetry,
        cancellationHold: reason => retainCancellation(config, queue, run, reason, cancellation?.hold) }, () => result.certifyDrain!());
      if (result.stderr) durableBytes(join(run, `${revision}.log`), result.stderr);
      recheck();
      if (result.error || result.signal || result.status !== 0 || result.stdout === null)
        throw Error(result.error?.message ?? (result.stderr?.trim() || `exit ${result.signal ?? result.status}`));
      endpoints.push({ revision, wall_s: elapsed() - start, inventory: parseDiagnosticRecord(JSON.parse(result.stdout)) });
      durableRecord(path, audit());
      return result.stdout;
    };
    let before: string, after: string;
    try { before = await observe(parent); after = await observe(tip); }
    finally { await closeSelection(hold); }
    const measured = audit();
    durableRecord(path, measured);
    return { before, after, audit: measured };
  } catch (error) {
    if (lifetime.stopping) throw new InventoryObservationInterrupted(cancelReason(lifetime.signal.reason), { cause: error });
    if (error instanceof WithdrawalRequested || queue.withdrawRequested(entry.id)) throw new WithdrawalRequested(entry.id);
    const reason = deadline.aborted ? budgetExceeded().message : String(error);
    throw Error(`could not observe tooling-types at ${revision}: ${reason}; logs ${run}`);
  } finally {
    try { config.log(`${observation} took ${elapsed().toFixed(1)} s; ${path}`); }
    finally { lifetime.complete(); }
  }
}

/** Work that evaluates the rules, admitted at the landing's rank and ended before the steps it chooses start (selection-memory.ts). */
async function selecting<T>(config: Config, tip: string, signal: AbortSignal, work: () => T): Promise<T> {
  const hold = await config.holdSelection(tip, signal);
  try { return work(); }
  finally { await closeSelection(hold); }
}

/** Run `steps` in the landing tree, prepared at `tip`, as `selected` narrows them. */
function runChecks(config: Config, queue: Queue, { base, tip, run, steps, selected, inventoryPolicy, cancellation }:
  { base: string; tip: string; run: string; steps: string[]; selected: Selected; inventoryPolicy: InventoryPolicy | undefined; cancellation: Cancellation }): Promise<Ran> {
  return config.runSteps({ tree: config.tree, target: config.target, run, commit: tip, acceptedBase: base, steps, interop: selected.interop, doctests: selected.doctests,
    rustTestReceipts: () => queue.results(),
    ...(selected.tooling ? { tooling: selected.tooling } : {}),
    ...(selected.rust ? { rust: selected.rust } : {}),
    rustRecords:selected.rustRecords,
    inventoryPolicy,
    ceiling: landingCeiling(selected.selection.estimate.seconds),
    env: config.env,signal:cancellation.signal,drainRetry:cancellation.waitForRetry,
    cancellationHold:reason=>retainCancellation(config,queue,run,reason,cancellation.hold),
    hold: reason => cancellation.hold(reason) });
}

/** What the changes of a landing may write to the generated inventories: a revert's own policy, or every records commit's nominations. */
async function landingPolicy(policy: typeof prepareInventoryPolicy, g: Git, base: string, members: readonly Entry[], observe: Parameters<typeof prepareInventoryPolicy>[3], home: string): Promise<InventoryPolicy> {
  const policies: InventoryPolicy[] = [];
  for (const member of members) policies.push(await policy(g, base, member, observe, sha => readLandedSpan(sha, home)));
  return { ...policies[0]!, pendingTypes: [...new Set(policies.flatMap(one => one.pendingTypes ?? []))] };
}

/**
 * Select the stack's landing steps and run them, inside the selection's own
 * reservation at the landing's rank, which it hands on to the run it chose
 * (selection-memory.ts): nothing is admitted between the selection and its
 * build. A stop when the landing ends before a verdict.
 */
async function selectAndRun(config: Config, queue: Queue, { base, tip, members }: Stack, cancellation: Cancellation, disk: PacedDisk): Promise<Checked | { stop: Stop }> {
  const effects = effectsOf(config), beganAt = effects.wallNow(), lead = members[0]!;
  const withdrawRequested = () => members.some(member => queue.withdrawRequested(member.id));
  let inventoryPolicy: InventoryPolicy | undefined;
  let observations: Awaited<ReturnType<typeof observeInventories>>["audit"] | undefined;
  let culprit: string | undefined;
  let censusRevertRange: RevertRange | undefined;
  let legacyTypes = false;
  try {
    const inventories = effects.inventories;
    if (inventories) {
      const g = git(config);
      // A revert lands alone (queue.ts's landsAlone).
      culprit = ownedCulprit(g, base, lead);
      legacyTypes = !!culprit && !hasInventoryWriters(g, tip);
      inventoryPolicy = await landingPolicy(inventories.policy, g, base, members, async (parent, end) => {
        const measured = await observeInventories(config, queue, lead, base, parent, culprit ?? end, cancellation, end);
        observations = measured.audit;
        censusRevertRange = { parent, tip: end };
        return measured;
      }, config.home);
    }
  } catch (error) {
    if (error instanceof InventoryObservationInterrupted) throw error;
    const run = queue.checking()?.run;
    if (error instanceof WithdrawalRequested) return { stop: { state: "withdrawn", run, message: "withdrawn during inventory preparation" } };
    return { stop: { state: "held", run, message: `held: ${(error as Error).message}` } };
  }
  queue.setStatus({ state: "checking", id: lead.id, sha: lead.sha, message: `selecting ${short(tip)}'s steps on main ${short(base)}` });
  let selectionHold: JobAdmission;
  try { selectionHold = await config.holdSelection(tip, cancellation.signal); }
  catch (error) {
    if (cancellation.signal.aborted) return { stop: { state: "withdrawn", message: "withdrawn while its selection waited for memory" } };
    throw error;
  }
  try {
    let selected: Selected;
    try { selected = config.select(base, tip, pathsOf(members)); }
    catch (error) {
      const message = `the rules could not select ${short(tip)}'s steps: ${(error as Error).message}`;
      return { stop: { state: selectionInfrastructure(error) ? "held" : "refused", message } };
    }
    // The selection's work is done: its peak goes to its history before the steps it chose start.
    await closeSelection(selectionHold);
    const selectedAt = effects.wallNow();
    const steps = landingSteps(selected.selection);
    reportRustRecordDecisions(selected.rustRecords,config.log);
    reportAbsent(selected.absent,line=>config.log(`${short(tip)}: ${line}`));
    const run = join(config.home, "runs", `${short(tip)}-${selectedAt}`);
    if (observations) durableRecord(join(run, inventoryObservations), observations);
    queue.update({ run, selected_at: new Date(selectedAt).toISOString() });
    queue.setStatus({ state: "checking", id: lead.id, sha: lead.sha, run, message: `${steps.join(" ")} on ${short(tip)}, ~${Math.round(selected.selection.estimate.seconds)} s` });
    config.log(`${members.map(member => short(member.sha)).join(" ")} as ${short(tip)} on main ${short(base)}: ${steps.join(" ") || "nothing to run"}; deferred ${deferredSteps(selected.selection).join(" ") || "none"}`
      +(selected.tooling?.deferred.length && deferredSteps(selected.selection).includes("tooling") ? `; slow tests left to the full check: ${selected.tooling.deferred.join(" ")}` : ""));
    let ran: Ran;
    if (!steps.length) ran = { state: "green", message: "nothing to run", run, steps: [], pending: [], refresh: [], wall_s: 0 };
    else {
      if(withdrawRequested())return { stop: {state:'withdrawn',run,message:'withdrawn before the landing tree was prepared'} };
      // A selection that builds waits for its target's disk beside the queue.
      if(steps.includes('build')||steps.includes('doctests')||steps.some(workspaceTestStep)){
        const {reading}=disk.read();
        if(!reading.admitted)return { stop: {state:'held',run,message:`held for disk: ${describeReading(reading)}; its build returns at its original arrival once statfs admits`,
          diskHold:{target:resolve(config.target),freeBytes:reading.freeBytes,floorBytes:reading.floorBytes,mount:reading.mount}} };
      }
      try { config.prepare(tip); }
      catch (error) { return { stop: { state: "held", run, message: `the landing tree could not be prepared at ${short(tip)}: ${(error as Error).message}` } }; }
      ran = await runChecks(config, queue, { base, tip, run, steps, selected, inventoryPolicy: legacyTypes ? undefined : inventoryPolicy, cancellation });
      // What the steps cost is for the next estimate; it never decides this one.
      try { effects.recordCosts(config.home, ran, selected.kind); } catch (error) { config.log(`costs not recorded: ${String(error)}`); }
    }
    if (observations) {
      const total = (effects.wallNow() - beganAt) / 1000;
      config.log(`revert landing ${short(tip)}: ${total.toFixed(1)} s including ${observations.wall_s.toFixed(1)} s for tooling-types observations${total > LANDING_BUDGET_SECONDS ? `; exceeded the ${LANDING_BUDGET_SECONDS} s landing budget` : ""}`);
    }
    return { selected, steps, run, ran, culprit, censusRevertRange, legacyTypes, inventoryPolicy };
  } finally { await closeSelection(selectionHold); }
}

/** After main moved to the landing's tip: push it once, then finish each change by itself. */
function finishTogether(config: Config, queue: Queue, members: readonly Member[], selection: Selection | null, ran: Ran | null): Result[] {
  const pushed = pushLanded(config), batch = members.length > 1 ? members.map(member => member.id) : undefined;
  return members.map(member => finishLanding(config, queue, member, member.base!, member.tip!, selection, ran, null, batch, pushed));
}
const pushLanded = (config: Config): Pushed => config.remote ? effectsOf(config).git.push(git(config), config.remote) : { ok: true };

/** After main moved to `tip`: push it, give the task's tree back, delete its branch, answer. `batch` names the changes it landed with. */
function finishLanding(config: Config, queue: Queue, entry: Entry, base: string, tip: string, selection: Selection | null, ran: Ran | null, note: string | null,
  batch?: string[], pushed = pushLanded(config)): Result {
  const g = git(config);
  const { censusRevert, censusRevertRange } = queue.checking()?.inventoryPublication ?? {};
  // Main has moved: what follows tidies up, and its failures are reported, never a reason to un-land.
  let pool: ReturnType<Pool["release"]> | null = null;
  try { pool = entry.branch && config.pool ? config.pool.release(entry.branch, entry.sha) : null; }
  catch (error) { pool = { tree: null, state: "kept", reason: `the pool tree was not released: ${(error as Error).message}` }; }
  if (config.pool) {
    try { for (const line of presenceUpkeepLines(config.pool.migratePresence())) config.log(line); }
    catch (error) { config.log(`pool: worker presence migration failed: ${String(error)}`); }
  }
  let branch: BranchOutcome[] = [];
  try {
    const name=entry.branch, poolOwner=config.pool;
    if(name)branch=effectsOf(config).git.deleteBranch(g,name,entry.sha,config.remote,undefined,
      poolOwner?remove=>poolOwner.cleanupLocalBranch(name,entry.sha,remove):undefined);
  }
  catch (error) { branch = [{ where: "local", state: "kept", reason: (error as Error).message }]; }
  const commits = base === tip ? [] : effectsOf(config).git.commits(config, base, tip);
  const kept = branch.filter(b => b.state === "kept").map(b => `${b.where} branch kept: ${b.reason}`);
  if (pool?.state === "kept") kept.push(pool.reason!);
  const parts = [note ?? `LANDED ${short(entry.sha)} as ${short(tip)}: main is ${short(tip)}${batch ? `; ${batch.indexOf(entry.id) + 1} of ${batch.length} changes landed together` : ""}`,
    config.remote ? (pushed.ok ? `pushed to ${config.remote}` : `NOT pushed: ${"reason" in pushed ? pushed.reason : ""}; the next landing pushes it`) : "",
    ...kept, ran?.pending.length ? `${ran.pending.length} record row(s) pending, written after landing` : "",
    ran?.refresh.length ? `${ran.refresh.length} native refresh request(s), answered by the full check after landing` : ""].filter(Boolean);
  return queue.answer(entry, { state: "landed", message: parts.join("; "), base, tip, commits, pushed: pushed.ok, branch, pool: pool?.tree?.path ?? null, ...(batch ? { batch } : {}),
    ...(censusRevert ? { censusRevert } : {}),
    ...(censusRevertRange ? { censusRevertRange } : {}),
    ...(ran ? { run: ran.run, wall_s: Math.round(ran.wall_s), pending: ran.pending, refresh: ran.refresh } : {}),
    ...(selection ? { landing: landingSteps(selection), deferred: deferredSteps(selection), estimate_s: Math.round(selection.estimate.seconds) } : {}) });
}

type LandingCosts = ReturnType<typeof readLandingCosts>;

/** Add only measurements compatible with the estimate's CPU basis. */
export function updateLandingCosts(current: LandingCosts, ran: Ran, kind: ChangeKind) {
  const steps = Object.fromEntries([...current].map(([key,row])=>[key,{...row,cpu_measure:landingCpuMeasure(key)}]));
  // A scoped step ran only part of its work. The estimate scales the full step's cost.
  const narrowed = new Set([...(ran.scopes?.tooling?.files ? ["tooling"] : []), ...(ran.scopes?.rust?.length ? ["tests"] : [])]);
  const record = (name: string, { verdict, cpu, cpu_measure, wall }: Pick<StepResult, "verdict" | "cpu" | "cpu_measure" | "wall">) => {
    if (verdict !== "PASS" || cpu_measure !== landingCpuMeasure(name) || !(typeof cpu === "number" && Number.isFinite(cpu) && cpu >= 0)) return;
    steps[costKey(name, kind)] = { cpu, cpu_measure, ...(typeof wall === "number" && wall > 0 ? { wall } : {}) };
  };
  for (const step of ran.steps) {
    if (!narrowed.has(step.name)) record(step.name, step);
    if (step.name === "doctests" && step.preparation) record(DOCTEST_PREPARATION, step.preparation);
  }
  return { version: 2, steps: Object.fromEntries(Object.entries(steps).sort(([a], [b]) => a < b ? -1 : 1)) };
}

/** The steps that passed, by what they cost, for the next estimate (selection.ts's costs). */
export function recordCosts(home: string, ran: Ran, kind: ChangeKind): void {
  const file = join(home, "costs.json");
  withStateWrite(file,2,()=>durableRecord(file, updateLandingCosts(readLandingCosts(file), ran, kind)));
}

type RunRetention = { list(path: string): string[]; modified(path: string): number; remove(path: string): void };
const liveRunRetention: RunRetention = { list: readdirSync, modified: path => statSync(path).mtimeMs, remove: removeRun };

/** Delete run directories older than `days`. */
export function prune(dir: string, days: number, now = Date.now(), files = liveRunRetention): string[] {
  const removed: string[] = [];
  let names: string[] = [];
  try { names = files.list(dir); } catch { return removed; }
  for (const name of names) {
    const path = join(dir, name);
    try { if (now - files.modified(path) > days * 86_400_000) { files.remove(path); removed.push(path); } } catch { /* gone */ }
  }
  return removed;
}

/** The landing tree at `tip`, with the inputs no commit carries, linked by the tree's own linker as a gate tree's are. */
export function prepareTree(root: string, tree: string, tip: string, env?: NodeJS.ProcessEnv): void {
  const run = (args: string[], cwd: string) => {
    const r = spawnSync("git",gitArguments( args), { cwd, env: env ?? process.env, encoding: "utf8" });
    if (r.status !== 0) throw new Error(`git ${args.join(" ")}: ${(r.stderr ?? "").trim()}`);
  };
  if (!existsSync(join(tree, ".git"))) run(["worktree", "add", "-q", "--detach", tree, tip], root);
  else {
    // Nobody edits this tree: anything in it that is not the commit is a previous check's.
    run(["checkout", "-q", "--detach", "--force", tip], tree);
    run(rebuildIndexArguments(tip), tree);
    run(["clean", "-fdq", "-e", "third_party", "-e", "node_modules", "-e", "**/node_modules"], tree);
  }
  linkTree(tree, "gate", root, { env: env ?? process.env });
}

/** The service's configuration on this machine: the shared checkout, origin, the landing tree and target, the pool. */
export function machineConfig(root: string, select: Config["select"], log: Config["log"] = line => console.log(`landing: ${line}`),
  pool: () => Config["pool"] = () => existsSync(POOL_HOME) ? new Pool(POOL_HOME, { root }, linkInputs(root)) : null): Config {
  const {home,tree,target}=landingLayout();
  return {
    home, root, remote: "origin", tree, target, pool: pool(), together: TOGETHER,
    select, holdSelection: (tip, signal) => holdSelection("service", tip, target, { ...(signal ? { signal } : {}), report: log }),
    prepare: tip => prepareTree(root, tree, tip), runSteps: runLanding,watchWithdrawals:createWithdrawalWatch, log, restartAfter: ownCode,
    retain: () => { retainTarget(target, { host: hostObservations(process.env), log }); },
  };
}


/** The budget the selection fits: ten minutes on this machine's slots. */
export const landingBudget = () => machineBudget(cpus().length);

runAsCommand(import.meta.url, () => {
  if (process.argv.length !== 3 || process.argv[2] !== "--observe-tooling-types")
    throw Error("usage: service.ts --observe-tooling-types (landing tree from recorded command on stdin)");
  const tree = readFileSync(0, "utf8");
  if (!tree || tree !== process.cwd()) throw Error("tooling-types observation requires its prepared landing tree");
  process.stdout.write(observeToolingTypes(tree));
});
