import {gitArguments} from "../gate/git-arguments/main.ts";
import {rebuildIndexArguments} from "../gate/worktree-index.ts";
import {withStateWrite} from '../gate/state-file.ts';
// The landing service: the queue drained one change at a time, against the
// newest main (docs/workflow.md, "Landing: the landing check").
//
// For each change, in queue order:
//
//   1. rebase it onto main; a conflict refuses it, naming the files; a change
//      from issue N's branch that does not name the issue says "Fixes #N"
//      (tooling/tasks/links.ts), so the issue closes when main reaches it;
//   2. select its landing steps (selection.ts over owed-range.ts's answer);
//   3. run them in the landing tree (run.ts); red refuses it with the failing
//      steps and the run's directory; an unfinished measurement holds it;
//   4. move main to it, by compare-and-swap; if main moved meanwhile, check it
//      again on the new main;
//   5. push main, give the task's pool tree back at the new main, and delete
//      the task's branch here and on the remote. A tree something still uses,
//      or with work left in it, stays on its branch, and the pool's next
//      upkeep resets it once neither holds (pool.ts's release);
//   6. between runs, evict the target's incremental state that the last
//      builds did not use, under cargo's own profile locks
//      (gate/incremental-retention.ts).
//
// One service drains at a time (the owner lock); a crash puts the change it
// was checking back in front, or, when main already moved to it, finishes
// the landing. Runs older than three days are deleted: the logs are the
// evidence, and they are kept that long.
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, readdirSync, statSync } from "node:fs";
import { cpus } from "node:os";
import { basename, join, resolve } from "node:path";
import { setImmediate as yieldToSignals } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { advanceMain, changedPaths, commitMessage, deleteBranch, hasCommit, hasInventoryWriters, isAncestor, landingReplay, pushedMain, pushMain, revParse, treeOf, type BranchOutcome, type Git } from "./git.ts";
import { acquire } from "./lock.ts";
import { Pool, POOL_HOME, linkInputs, presenceUpkeepLines } from "./pool.ts";
import { Queue, readLandedSpan, UnreadableWaitingSubmissionError, type Checking, type Entry, type Result } from "./queue.ts";
import { createWithdrawalWatch, WithdrawalRequested, type WithdrawalWatch } from './withdrawal-watch.ts';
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
import { runAsCommand } from "../differential/command-entry/main.ts";
import { assertInventoryPublication, keepCheckedDiagnostics, observeToolingTypes, ownedCulprit, prepareInventoryPolicy, publishInventories } from "./inventories.ts";
import type { RevertRange } from "../full-check/git.ts";

export const KEEP_DAYS = 3;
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
    if (recovered) answered.push(recovered);
    if (recovered?.state === "held" && queue.checking()) {
      reportHold(recovered.message);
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
      const cancellation=withdrawals.entry(entry.id);
      let result: Result;
      try { result = await landOne(config, queue, entry,{...cancellation,hold:reportHold},disk); }
      catch (error) {
        if (error instanceof InventoryObservationInterrupted) return { state: "drained", answered };
        if (error instanceof UnreadableWaitingSubmissionError) throw error;
        result = unfinished(config, queue, error);
      }
      finally{cancellation.close();currentHold=undefined;}
      answered.push(result);
      config.log(`${result.state.toUpperCase()} ${short(entry.sha)}: ${result.message}`);
      if (result.state === "held" && queue.checking()?.inventoryPublication) {
        reportHold(result.message);
        return { state: "held", answered };
      }
      // Between runs, still under the drain lock every landing build runs in.
      // Retention never decides a landing: a failure is a log line.
      try { config.retain?.(); } catch (error) { config.log(`incremental retention failed: ${String(error)}; ${short(entry.sha)}'s answer stands`); }
      if (result.state === "landed" && result.base && result.tip && config.restartAfter?.(effectsOf(config).git.changedPaths(git(config), result.base, result.tip))) {
        queue.setStatus({ state: "idle", message: "restarting to run the code that just landed" });
        return { state: "restart", answered };
      }
    }
    pushIfBehind(config);
    effects.prune(join(config.home, "runs"), KEEP_DAYS);
    const kept = queue.checking() ? null : releaseLanding(config);
    released = true;
    queue.setStatus({ state: "idle", ...(kept ? { message: kept } : {}) });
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

function recoveredPublication(config: Config, queue: Queue, checking: Checking): Result | undefined {
  if (!checking.inventoryPublication) return undefined;
  try {
    if (checking.inventoryPublication.tip !== checking.tip) throw Error("its publication does not name the recorded tip");
    (effectsOf(config).inventories?.assert ?? assertInventoryPublication)(git(config), checking.inventoryPublication);
  } catch (error) {
    return queue.answer(checking, { state: "held", base: checking.base, tip: checking.tip, run: checking.run,
      message: `held: cannot certify recovered inventory publication: ${(error as Error).message}` }, { retainChecking: true });
  }
  return undefined;
}

/** A change the service was checking when it stopped: landed already, or checked again from the front. */
export async function recoverInterruptedLanding(config: Config, queue: Queue,withdrawals:WithdrawalWatch,reportHold:(reason:string)=>void): Promise<Result | null> {
  const checking = queue.checking();
  if (!checking) return null;
  const main = effectsOf(config).git.revParse(git(config), "refs/heads/main");
  if (checking.phase === "landing" && checking.base && checking.tip && effectsOf(config).git.isAncestor(git(config), checking.tip, main)) {
    const invalid = recoveredPublication(config, queue, checking);
    if (invalid) return invalid;
    config.log(`${short(checking.sha)} landed before the service stopped; finishing it`);
    return finishLanding(config, queue, checking, checking.base, checking.tip, null, null, null);
  }
  const observation = checking.run && basename(checking.run).startsWith(inventoryRunPrefix) ? checking.run : undefined;
  if (observation) {
    try { certifyCandidateGroups(observerGroups(observation)); }
    catch (error) {
      return queue.answer(checking, { state: "held", base: checking.base, tip: checking.tip, run: observation,
        message: `held: cannot certify recovered tooling-types observation: ${String(error)}; logs ${observation}` }, { retainChecking: true });
    }
  }
  if(queue.withdrawRequested(checking.id)){
    const cancellation=withdrawals.entry(checking.id);
    try{
      if(checking.run&&!observation)await effectsOf(config).closeRecovered({tree:config.tree,target:config.target,run:checking.run,commit:checking.tip??checking.sha,steps:[],env:config.env,
        drainRetry:cancellation.waitForRetry,cancellationHold:reason=>retainCancellation(config,queue,checking,checking.run!,reason,reportHold)});
      return queue.answer(checking,{state:'withdrawn',message:'withdrawn after restart: its recorded groups and gate root are certified empty',...(checking.run?{run:checking.run}:{})});
    }finally{cancellation.close();}
  }
  config.log(`${short(checking.sha)} was being checked when the service stopped; checking it again`);
  queue.requeue();
  return null;
}

function retainCancellation(config:Config,queue:Queue,entry:Checking,run:string,reason:string,reportHold?:((reason:string)=>void)):void{
  const message=`service held: cancellation of ${entry.id} could not prove its drain: ${reason}; run ${run}; retry certification with node tooling/landing/check.ts withdraw ${entry.id}`;
  queue.answer(queue.checking()??entry,{state:'held',...(entry.base?{base:entry.base}:{}),...(entry.tip?{tip:entry.tip}:{}),run,message},{retainChecking:true});
  if(reportHold)reportHold(message);
  else{queue.setStatus({state:'held',id:entry.id,sha:entry.sha,run,message});config.log(message);}
}

/**
 * A check that threw: the change landed if main already moved to it, and is
 * held for a person otherwise. Only a step seen to fail refuses a change; one
 * change that cannot be checked never stops the queue behind it.
 */
function unfinished(config: Config, queue: Queue, error: unknown): Result {
  const checking = queue.checking()!;
  config.log(`checking ${short(checking.sha)} failed: ${String(error)}`);
  if (checking.phase === "landing" && checking.base && checking.tip && effectsOf(config).git.isAncestor(git(config), checking.tip, effectsOf(config).git.revParse(git(config), "refs/heads/main"))) {
    const invalid = recoveredPublication(config, queue, checking);
    if (invalid) return invalid;
    return finishLanding(config, queue, checking, checking.base, checking.tip, null, null, null);
  }
  return queue.answer(checking, { state: "held", message: `held: the check could not finish: ${(error as Error)?.message ?? String(error)}`,
    ...(checking.base ? { base: checking.base } : {}), ...(checking.tip ? { tip: checking.tip } : {}), ...(checking.run ? { run: checking.run } : {}) });
}

function pushIfBehind(config: Config): void {
  if (!config.remote || effectsOf(config).git.pushed(git(config), config.remote)) return;
  const pushed = effectsOf(config).git.push(git(config), config.remote);
  config.log(pushed.ok ? `pushed main to ${config.remote}` : `main is not on ${config.remote}: ${pushed.reason}`);
}

export async function landOne(config: Config, queue: Queue, entry: Checking,cancellation?:Cancellation,disk?:PacedDisk): Promise<Result> {
  const g = git(config);
  if (queue.withdrawRequested(entry.id)) return queue.answer(entry, { state: "withdrawn", message: "withdrawn before its check started" });
  if (!effectsOf(config).git.hasCommit(g, entry.sha)) return queue.answer(entry, { state: "refused", message: `${short(entry.sha)} is not a commit in ${config.root}` });
  for (let round = 1; round <= 3; round++) {
    if(queue.withdrawRequested(entry.id))return queue.answer(entry,{state:'withdrawn',message:'withdrawn before another check started'});
    const base = effectsOf(config).git.revParse(g, "refs/heads/main");
    queue.setStatus({ state: "checking", id: entry.id, sha: entry.sha, message: `rebasing onto main ${short(base)}` });
    const replay = effectsOf(config).git.replay(g, base, entry.sha, entry.branch, config.log);
    if (replay.state !== 'check') {
      if (replay.state === 'already') return finishLanding(config, queue, entry, base, base, null, null, replay.message);
      return queue.answer(entry, {state:replay.state, base, message:replay.message});
    }
    const {tip} = replay;
    queue.update({ base, tip, phase: "checking" });
    const paths = effectsOf(config).git.changedPaths(g, base, tip);
    const checked = await selectAndRun(config, queue, entry, base, tip, paths, cancellation, disk);
    if ("answer" in checked) return checked.answer;
    const { selected, steps, run, ran, culprit, censusRevertRange, legacyTypes } = checked;
    const facts = { base, tip, run, landing: steps, deferred: deferredSteps(selected.selection),
      ...(selected.tooling?.deferred.length && deferredSteps(selected.selection).includes("tooling") ? { deferred_tests: selected.tooling.deferred } : {}), estimate_s: Math.round(selected.selection.estimate.seconds), wall_s: Math.round(ran.wall_s), pending: ran.pending, refresh: ran.refresh };
    if(ran.state==='cancelled')return queue.answer(entry,{state:'withdrawn',...facts,message:'withdrawn: its owned commands, scopes and reservation have drained'});
    if (ran.state === "red") return queue.answer(entry, { state: "refused", ...facts, message: `red: ${ran.message}` });
    if (ran.state === "held") return queue.answer(entry, { state: "held", ...facts, message: `held: ${ran.message}` });
    if (queue.withdrawRequested(entry.id)) return queue.answer(entry, { state: "withdrawn", ...facts, message: "withdrawn while it was checked: green, and not landed" });
    let inventoryPublication: ReturnType<typeof publishInventories> | undefined;
    try {
      if (legacyTypes && !ran.steps.some(row => row.name === "tooling-types" && row.verdict === "PASS"))
        throw Error("the older tooling-types checker did not pass");
      inventoryPublication = legacyTypes ? keepCheckedDiagnostics(g, tip, base) :
        effectsOf(config).inventories?.publish(g, tip, ran, tip === base ? commitMessage(g, entry.sha) : undefined);
    }
    catch (error) { return queue.answer(entry, { state: "held", ...facts, message: `held: ${(error as Error).message}; logs ${run}` }); }
    const published = inventoryPublication?.tip ?? tip;
    if (inventoryPublication && !paths.length && published === tip)
      return queue.answer(entry, { state: "withdrawn", ...facts, message: "withdrawn: nothing left after replay; no inventory rows regenerated" });
    if (inventoryPublication && culprit) {
      inventoryPublication.censusRevert = culprit;
      if (censusRevertRange) inventoryPublication.censusRevertRange = censusRevertRange;
    }
    try {
      const receipt = effectsOf(config).verdict(config.home, {
        commit: published, tree: effectsOf(config).git.treeOf(g, published), submission: entry.sha, landing: entry.id, base, selected, ran,
        toolingInventoryChanged: published !== tip,
      });
      if (!receipt) config.log(`landing verdict ${short(published)}: no portable contract; the core will execute its requested steps`);
    } catch (error) { config.log(`landing verdict ${short(published)} could not be recorded: ${String(error)}`); }
    const publication=queue.publish(entry.id,()=>{
      queue.setStatus({ state: "landing", id: entry.id, sha: entry.sha, run, message: `main ${short(base)} -> ${short(published)}` });
      return effectsOf(config).git.advance(g,base,published);
    }, inventoryPublication);
    if(publication.withdrawn)return queue.answer(entry,{state:'withdrawn',...facts,message:'withdrawn after its check drained, before main advanced'});
    const advanced=publication.result;
    if (!advanced.ok && "moved" in advanced) { config.log(`main moved to ${short(advanced.moved)} during the check; checking ${short(entry.sha)} again on it`); continue; }
    if (!advanced.ok) return queue.answer(entry, { state: "held", ...facts, message: `held: green, but ${advanced.blocked}` });
    return finishLanding(config, queue, entry, base, published, selected.selection, ran, null);
  }
  return queue.answer(entry, { state: "held", message: "main moved under three checks of it in a row" });
}

type Checked = { selected: Selected; steps: string[]; run: string; ran: Ran; culprit?: string; censusRevertRange?: RevertRange; legacyTypes: boolean };
type Cancellation = { signal: AbortSignal; waitForRetry: () => Promise<void>; hold: (reason: string) => void };

/** Prepare each endpoint synchronously, then lend the checkout to the
 * read-only checker until its recorded group has drained. */
export async function observeInventories(config: Config, queue: Queue, entry: Checking, base: string, parent: string, culprit: string,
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
        cancellationHold: reason => retainCancellation(config, queue, entry, run, reason, cancellation?.hold) }, () => result.certifyDrain!());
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

/**
 * Select `tip`'s landing steps and run them, inside the selection's own
 * reservation at the landing's rank, which it hands on to the run it chose
 * (selection-memory.ts): nothing is admitted between the selection and its
 * build. An answer when the change stops before a verdict.
 */
async function selectAndRun(config: Config, queue: Queue, entry: Checking, base: string, tip: string, paths: string[], cancellation?: Cancellation, disk?: PacedDisk): Promise<Checked | { answer: Result }> {
  const beganAt = effectsOf(config).wallNow();
  let inventoryPolicy: Awaited<ReturnType<typeof prepareInventoryPolicy>> | undefined;
  let observations: Awaited<ReturnType<typeof observeInventories>>["audit"] | undefined;
  let culprit: string | undefined;
  let censusRevertRange: RevertRange | undefined;
  let legacyTypes = false;
  try {
    const inventories = effectsOf(config).inventories;
    if (inventories) {
      const g = git(config);
      culprit = ownedCulprit(g, base, entry);
      legacyTypes = !!culprit && !hasInventoryWriters(g, tip);
      inventoryPolicy = await inventories.policy(g, base, entry, async (parent, end) => {
        const measured = await observeInventories(config, queue, entry, base, parent, culprit ?? end, cancellation, end);
        observations = measured.audit;
        censusRevertRange = { parent, tip: end };
        return measured;
      }, sha => readLandedSpan(sha, config.home));
    }
  } catch (error) {
    if (error instanceof InventoryObservationInterrupted) throw error;
    const run = queue.checking()?.run;
    if (error instanceof WithdrawalRequested) return { answer: queue.answer(entry, { state: "withdrawn", base, tip, run, message: "withdrawn during inventory preparation" }) };
    return { answer: queue.answer(entry, { state: "held", base, tip, run, message: `held: ${(error as Error).message}` }) };
  }
  queue.setStatus({ state: "checking", id: entry.id, sha: entry.sha, message: `selecting ${short(tip)}'s steps on main ${short(base)}` });
  let selectionHold: JobAdmission;
  try { selectionHold = await config.holdSelection(tip, cancellation?.signal); }
  catch (error) {
    if (cancellation?.signal.aborted) return { answer: queue.answer(entry, { state: "withdrawn", base, tip, message: "withdrawn while its selection waited for memory" }) };
    throw error;
  }
  try {
    let selected: Selected;
    try { selected = config.select(base, tip, paths); }
    catch (error) {
      const message = `the rules could not select ${short(tip)}'s steps: ${(error as Error).message}`;
      return { answer: queue.answer(entry, { state: selectionInfrastructure(error) ? "held" : "refused", base, tip, message }) };
    }
    // The selection's work is done: its peak goes to its history before the steps it chose start.
    await closeSelection(selectionHold);
    const selectedAt = effectsOf(config).wallNow();
    const steps = landingSteps(selected.selection);
    reportRustRecordDecisions(selected.rustRecords,config.log);
    reportAbsent(selected.absent,line=>config.log(`${short(tip)}: ${line}`));
    const run = join(config.home, "runs", `${short(tip)}-${selectedAt}`);
    if (observations) durableRecord(join(run, inventoryObservations), observations);
    queue.update({ run, selected_at: new Date(selectedAt).toISOString() });
    queue.setStatus({ state: "checking", id: entry.id, sha: entry.sha, run, message: `${steps.join(" ")} on ${short(tip)}, ~${Math.round(selected.selection.estimate.seconds)} s` });
    config.log(`${short(entry.sha)} as ${short(tip)} on main ${short(base)}: ${steps.join(" ") || "nothing to run"}; deferred ${deferredSteps(selected.selection).join(" ") || "none"}`
      +(selected.tooling?.deferred.length && deferredSteps(selected.selection).includes("tooling") ? `; slow tests left to the full check: ${selected.tooling.deferred.join(" ")}` : ""));
    let ran: Ran;
    if (!steps.length) ran = { state: "green", message: "nothing to run", run, steps: [], pending: [], refresh: [], wall_s: 0 };
    else {
      if(queue.withdrawRequested(entry.id))return { answer: queue.answer(entry,{state:'withdrawn',base,tip,run,message:'withdrawn before the landing tree was prepared'}) };
      // A selection that builds waits for its target's disk beside the queue.
      if(steps.includes('build')||steps.includes('doctests')||steps.some(workspaceTestStep)){
        const {reading}=(disk??effectsOf(config).disk(config)).read();
        if(!reading.admitted)return { answer: queue.answer(entry,{state:'held',base,tip,run,message:`held for disk: ${describeReading(reading)}; its build returns at its original arrival once statfs admits`,
          diskHold:{target:resolve(config.target),freeBytes:reading.freeBytes,floorBytes:reading.floorBytes,mount:reading.mount}}) };
      }
      try { config.prepare(tip); }
      catch (error) { return { answer: queue.answer(entry, { state: "held", base, tip, run, message: `the landing tree could not be prepared at ${short(tip)}: ${(error as Error).message}` }) }; }
      ran = await config.runSteps({ tree: config.tree, target: config.target, run, commit: tip, acceptedBase: base, steps, interop: selected.interop, doctests: selected.doctests,
        rustTestReceipts: () => queue.results(),
        ...(selected.tooling ? { tooling: selected.tooling } : {}),
        ...(selected.rust ? { rust: selected.rust } : {}),
        rustRecords:selected.rustRecords,
        inventoryPolicy: legacyTypes ? undefined : inventoryPolicy,
        ceiling: landingCeiling(selected.selection.estimate.seconds),
        env: config.env,signal:cancellation?.signal,drainRetry:cancellation?.waitForRetry,
        cancellationHold:reason=>retainCancellation(config,queue,{...entry,base,tip},run,reason,cancellation?.hold),
        hold: reason => cancellation?cancellation.hold(reason):queue.setStatus({ state: "held", id: entry.id, sha: entry.sha, run, message: reason }) });
      // What the steps cost is for the next estimate; it never decides this one.
      try { effectsOf(config).recordCosts(config.home, ran, selected.kind); } catch (error) { config.log(`costs not recorded: ${String(error)}`); }
    }
    if (observations) {
      const total = (effectsOf(config).wallNow() - beganAt) / 1000;
      config.log(`revert landing ${short(tip)}: ${total.toFixed(1)} s including ${observations.wall_s.toFixed(1)} s for tooling-types observations${total > LANDING_BUDGET_SECONDS ? `; exceeded the ${LANDING_BUDGET_SECONDS} s landing budget` : ""}`);
    }
    return { selected, steps, run, ran, culprit, censusRevertRange, legacyTypes };
  } finally { await closeSelection(selectionHold); }
}

/** After main moved to `tip`: push it, give the task's tree back, delete its branch, answer. */
function finishLanding(config: Config, queue: Queue, entry: Entry, base: string, tip: string, selection: Selection | null, ran: Ran | null, note: string | null): Result {
  const g = git(config);
  const { censusRevert, censusRevertRange } = queue.checking()?.inventoryPublication ?? {};
  // Main has moved: what follows tidies up, and its failures are reported, never a reason to un-land.
  const pushed = config.remote ? effectsOf(config).git.push(g, config.remote) : { ok: true as const };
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
  const parts = [note ?? `LANDED ${short(entry.sha)} as ${short(tip)}: main is ${short(tip)}`,
    config.remote ? (pushed.ok ? `pushed to ${config.remote}` : `NOT pushed: ${"reason" in pushed ? pushed.reason : ""}; the next landing pushes it`) : "",
    ...kept, ran?.pending.length ? `${ran.pending.length} record row(s) pending, written after landing` : "",
    ran?.refresh.length ? `${ran.refresh.length} native refresh request(s), answered by the full check after landing` : ""].filter(Boolean);
  return queue.answer(entry, { state: "landed", message: parts.join("; "), base, tip, commits, pushed: pushed.ok, branch, pool: pool?.tree?.path ?? null,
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
    home, root, remote: "origin", tree, target, pool: pool(),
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
