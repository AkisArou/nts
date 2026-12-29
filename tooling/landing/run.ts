import {GNU_CPU_MEASURE,type GnuTime} from '../gate/step-time.ts';
import type {StepDiagnostics} from '../gate/step-result.ts';
// Run a change's landing steps in a tree: the gate's own steps, through its own
// runner, in the landing check's profile.
//
// **The compiler builds first, in the incremental `nts-dev` profile**, as
// pinned.sh builds before the gate: the steps drive it (NTS_BIN), and a warm
// tree rebuilds only the crates a change reaches. `tests` and `doctests`
// build in the same profile (NTS_TEST_PROFILE), so their crates are the ones
// the compiler was built from. Then every other landing step runs in one
// `sh tooling/gate/all.sh` under the canonical environment
// (canonical-environment.ts), with the run's slots, memory reservation and
// summary.json the runner keeps.
//
// **Doctests need no compiler.** Their examples compile against libraries and
// never run `nts` (the step table states no build dependency for them, and
// their routes carry no NTS_BIN), so a change that owes doctests but not the
// build, such as a comment edit in a crate with doc examples, prepares only
// their libraries (`--no-compiler`) in the same admitted preparation, and its
// doctest row keeps that preparation's evidence.
//
// **Memory is the machine's line's to admit** (tooling/gate/live-admission.ts),
// at the rank the caller names (NTS_MEMORY_PRIORITY): the service's runs at
// the landing rank, ahead of agents' work and the full check, and an agent's
// own `check.ts rerun` at the agent rank. The build starts as a job of its
// own in the line (`landing-build`), and ends before the gate run, whose
// steps each start in the line in turn, each first in line; nothing is kept
// for the landing between them (live-admission.ts).
//
// **Memory pressure is a wait, never a verdict.** A step the runner reports as
// an instrument failure of kind memory-pressure runs again, alone, in a run
// whose steps start once the line has room, keeping every result that
// completed. **A full disk is a wait too**: a step whose own error was ENOSPC
// (instrument kind disk-full) runs again once, after its filesystem admits
// again by statfs; a second disk-full holds the change by name, never
// retried again. One known only from the text of its own output, with no
// errno behind it, takes the verdict it failed with the second time, so a
// step that prints the text and fails for another reason is red after one
// retry. **An unanswered user manager is a wait too**: a step whose
// instrument is user-manager (a UserManagerError at the owner of the call,
// gate/user-manager.ts) runs again once, with the same selection, after the
// manager answers a liveness call within its bound; a second user-manager
// result, or a manager that never answers within the bound, holds the change
// by name. Any other unfinished measurement holds the change for a
// person; only a step that ran and failed refuses it.
//
// **A landing stops at its first red step.** The runner runs with
// NTS_GATE_FAIL_FAST, so the first step that runs and FAILs stops the run:
// steps still waiting never start, and every running step's scope is killed
// (SIGKILL to its whole cgroup) and drained, each drain bounded by the step
// scope's own 30 s (scopes/step-scope.ts), so the run ends within about 30 s of
// that FAIL. Only a FAIL stops it: memory pressure, a step at its time bound and
// every other INSTRUMENT verdict end their own step and leave the rest running.
// A cancelled step keeps the log it wrote until the kill, and its row names the
// step whose FAIL cancelled it. The full check runs every step: its culprit
// search needs each red.
//
// Lines a check prints for a case its record has no row for yet, or for a
// recorded case that got better (tooling/records/pending.ts), are listed as
// information: the full check writes those rows.
import { removable } from "../gate/run-temporary.ts";
import { createHash } from "node:crypto";
import { appendFileSync, existsSync, lstatSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { basename, dirname, join, relative } from "node:path";
import { gateCommand } from "../gate/affinity.ts";
import {ENVIRONMENT_EXPERIMENT} from '../gate/canonical-environment.ts';
import {FIXTURE_DEPENDENCY_CACHE} from '../gate/cache-capabilities.ts';
import {ENVIRONMENT_CONTEXT} from '../differential/oracle-seal/main.ts';
import { gateEnvironmentError } from "../gate/environment.ts";
import { hostEnvironment } from "../gate/host-environment.ts";
import { PREPARED_COMPILER, gateBinaryPinRoot, gateBinarySources, pinBinaries, type BinaryPin, type PreparedCompiler } from "../gate/binary-pins.ts";
import { diskFullFromOutput,failurePlace,instrumentPolicy,readStepInstrument,textOnlyDiskFull } from "../gate/step-result.ts";
import { TEST_PROFILE } from "../gate/test-profile.ts";
import {DiskCapacity} from '../gate/disk-capacity.ts';
import {userManagerAnswers} from '../gate/user-manager.ts';
import {hostObservations,parseUnreclaimed,type HostObservations} from '../gate/host-observations.ts';
import {rankGroup,recordRunPeak} from '../gate/live-admission.ts';
import { STANDING_GATE_POLICY } from "../gate/verdict-policy.ts";
import { cpus } from "node:os";
import { machineBudget } from "./selection.ts";
import { nodePin } from "../bootstrap/node.ts";
import { nodeToolchain } from "../gate/toolchain.ts";
import { candidateCommandAsync,certifyCandidateGroups } from "./candidate-environment.ts";
import { isListedLine, isRefreshLine } from "../records/pending.ts";
import { admitJob, type JobAdmission } from "../gate/job-admission.ts";
import { lineDir } from "../gate/live-admission.ts";
import type { Priority } from "../gate/ranks.ts";
import { validContract, type VerdictContract } from "../gate/verdict-contract.ts";
import { durableRecord } from "../gate/durable-record.ts";
import { INVENTORY_POLICY, type InventoryPolicy } from "../gate/landing-inventory-output.ts";
import { ACCEPTED_BASE } from "../gate/accepted-revision-data.ts";
import { inventoryPolicyPath } from "./inventories.ts";
import {readRustRecordDecisions,type RustRecordDecisionAtRevision} from '../gate/rust-selector-decision.ts';
import {registerCommandCloser} from '../differential/command-entry/main.ts';
import {fileURLToPath} from 'node:url';
import {WithdrawalRequested} from './withdrawal-watch.ts';
import {FAIL_FAST_STOP} from '../gate/fail-fast.ts';
import { historyFile, readCostHistory, rustTestCharge, writeCostHistory, type RustTestCharge } from "../gate/step-scheduling.ts";
import { RUST_TEST_COMMON, RUST_TEST_NATIVE } from "../gate/narrowed-steps.ts";
import type { Result } from "./queue.ts";

const BUILD_OWNER=new URL('../gate/build.ts',import.meta.url);
const SOURCE_ROOT=new URL('../../',import.meta.url);

export const PROFILE = TEST_PROFILE;
type BinaryIdentities = Record<string, string | null>;
export type StepResult = {
  name: string; verdict: "PASS" | "FAIL" | "INSTRUMENT" | "SKIPPED" | "NOT RUN"; reason?: string;
  /** A NOT RUN row's cause: the preparation step whose verdict stopped it. */
  needs?: string;
  /** A NOT RUN row's cause: the step whose FAIL cancelled it (fail-fast). */
  cancelledBy?: string;
  /** The runner's mark on a NOT RUN row its own stop ended (tooling/gate/fail-fast.ts). */
  stopped?: boolean;
  cpu?: number;cpu_measure?:string;gnu_time?:GnuTime;wall?: number; log?: string; accepted?: boolean; attempt?: number;
  instrument?: { kind?: string; verdict?: string; completedFailures?: number;
    /** A disk-full known only from the step's own output, and the verdict it failed with (step-result.ts's diskFullFromOutput). */
    evidence?: "output"; failed?: { verdict: "FAIL"; reason: string } };
  binaries?: BinaryIdentities;
  diagnostics?:StepDiagnostics;
  preparation?:Pick<StepResult,'verdict'|'cpu'|'cpu_measure'|'wall'|'log'|'attempt'>;
};
export type Ran = { state: "green" | "red" | "held" | "cancelled"; message: string; run: string; steps: StepResult[]; pending: string[]; refresh: string[]; wall_s: number;
  /** The narrowing the rules chose, so `check.ts rerun` runs a step as the landing did. */
  /** `tooling`: the tooling step's files and the slow tests left to the full check, when it ran narrowed.
   * `rust`: the Rust test targets the `tests` step ran, by root source, when it ran narrowed. */
  scopes?: { interop: string | null; doctests: string | null; tooling?: import('./selection.ts').ToolingScope; rust?: string[] };
  rustRecords?:RustRecordDecisionAtRevision[];
  contract?: VerdictContract; binaries?: BinaryIdentities };
export type RunOptions = {
  tree: string; target: string; run: string; commit: string;
  /** The accepted base captured when the landing selected this candidate. */
  acceptedBase?: string;
  inventoryPolicy?: InventoryPolicy;
  rustRecords?:readonly RustRecordDecisionAtRevision[];
  /** The landing steps, as all.sh names them; `build` is the compiler's build. */
  steps: readonly string[];
  interop?: string | null; doctests?: string | null;
  /** The tooling step's files and slow-list deferrals (selection.ts). */
  tooling?: import('./selection.ts').ToolingScope;
  /** The Rust test targets the `tests` step runs, by root source; absent, every target. */
  rust?: readonly string[];
  /** The service's authoritative answers, read only to bootstrap Rust charge history. */
  rustTestReceipts?: () => readonly Result[];
  /** The launcher's environment: only its host capabilities reach a step. */
  env?: NodeJS.ProcessEnv;
  /** The priority this run reserves memory at: the service's landings by default; `check.ts rerun` names an agent's. */
  priority?: Priority;
  /** Told when memory pressure sends steps back to run again. */
  hold?: (reason: string) => void;
  /** The command that builds the compiler; cargo in `nts-dev` by default. */
  build?: readonly string[];
  /** Variables the caller's code owns beyond the run's (a test's controls). */
  owned?: Readonly<Record<string, string>>;
  /** How many times memory pressure may send a step back before a person is asked. */
  attempts?: number;
  /** Installed toolchains; private fixtures supply their own installation root. */
  nodeInstallations?: string;
  /** Whether the first FAIL cancels the other steps: true (the landing's) unless a dry run says false. */
  failFast?: boolean;
  /** The most any step may run, in seconds: the landing check's ceiling (step-bound.ts's landingCeiling). */
  ceiling?: number;
  /** A submission's durable withdrawal watch, never an environment policy. */
  signal?:AbortSignal;
  /** Report retained ownership while cancellation has not proved its drain. */
  cancellationHold?:(reason:string)=>void;
  /** A repeated durable withdrawal wakes certification after a failed drain. */
  drainRetry?:()=>Promise<void>;
};

/** The run is a resource too: process shutdown waits for its actual drain
 * before reaching the older reservation closer. Move it after acquiring the
 * hold so reverse-acquisition shutdown preserves that order. */
export class RunLifetime{
  private readonly abort=new AbortController();
  readonly signal:AbortSignal;
  private readonly closed:Promise<void>;
  private readonly name:string;
  private resolve!:()=>void;
  private unregister:(()=>void)|undefined;
  constructor(signal:AbortSignal|undefined,name='landing run drain'){
    this.name=name;
    this.signal=signal?AbortSignal.any([signal,this.abort.signal]):this.abort.signal;
    this.closed=new Promise<void>(resolve=>{this.resolve=resolve;});this.move();
  }
  get stopping():boolean{return this.abort.signal.aborted;}
  move():void{
    this.unregister?.();
    this.unregister=registerCommandCloser(this.name,{cancel:reason=>this.abort.abort(reason),close:()=>this.closed});
  }
  complete():void{this.resolve();this.unregister?.();}
}

export async function certifyDrain(options:Pick<RunOptions,'cancellationHold'|'drainRetry'>,check:()=>void|Promise<void>):Promise<void>{
  for(;;){
    try{await check();return;}
    catch(error){
      options.cancellationHold?.(String(error));
      if(options.drainRetry){
        try{await options.drainRetry();continue;}
        catch(retry){options.cancellationHold?.(`drain retry watch failed: ${String(retry)}`);}
      }
      // This is retained ownership, not a rejected promise pretending that
      // children disappeared. The command lifetime's existing guard remains.
      await new Promise<void>(()=>{});
    }
  }
}

async function runCandidate(options:RunOptions,effects:LandingRunEffects,node:string,request:Parameters<typeof candidateCommandAsync>[1],launcher:NodeJS.ProcessEnv,gate=false,log?:string){
  options.signal?.throwIfAborted();
  const result=await effects.candidate(node,request,launcher,{signal:options.signal,retainDrain:true,groupDirectory:join(options.run,'candidate-groups'),cancelled:()=>options.cancellationHold?.('waiting for the owned candidate command and its children to close')});
  await certifyDrain(options,()=>result.certifyDrain?.());
  if(result.cancelled){
    if(log)effects.files.appendFileSync(log,`${result.stdout??''}${result.stderr??''}`);
    if(gate)await effects.certifyGateDrain(options,node,launcher,request.run,request.owned);
    options.signal?.throwIfAborted();
  }
  return result;
}

async function certifyGateDrain(options:RunOptions,node:string,launcher:NodeJS.ProcessEnv,run:string,owned:Record<string,string>):Promise<void>{
  await certifyDrain(options,async()=>{
    const owner=join(options.tree,'target/gate-scope-owner.json');
    // GateScopes claims its receipt before any scope can run and removes it
    // only after its root drains. Unlike existsSync, a broken alias is not an
    // absence fact. A remaining receipt needs the dead-owner reaper.
    try{if(!lstatSync(owner).isFile())throw Error('gate scope owner receipt is not a regular file');}
    catch(error){if((error as NodeJS.ErrnoException).code==='ENOENT')return;throw error;}
    const cleanup=await candidateCommandAsync(node,{
      tree:options.tree,run:join(run,'drain'),owned,
      command:[node,fileURLToPath(new URL('./gate-drain.ts',import.meta.url)),owner],
    },launcher,{retainDrain:true,groupDirectory:join(options.run,'candidate-groups')});
    await cleanup.certifyDrain?.();
    if(cleanup.error||cleanup.signal||cleanup.status!==0)throw Error(`gate scope drain could not be certified: ${cleanup.error?.message??cleanup.signal??cleanup.stderr??cleanup.status}`);
  });
}

/** A restart never replays a held cancellation into its still-owned tree.
 * Stored spawn facts grant only absence checks; the existing gate root owner
 * alone can reap its dead runner's scopes. No signal is reconstructed here. */
export async function recoverLandingCancellation(options:RunOptions,
  effects={groups:certifyCandidateGroups,gate:certifyGateDrain}):Promise<void>{
  const lifetime=new RunLifetime(undefined);
  try{
    await certifyDrain(options,()=>effects.groups(join(options.run,'candidate-groups')));
    await effects.gate(options,process.execPath,launcherEnvironment(options.env),options.run,options.owned??{});
  }finally{lifetime.complete();}
}


/**
 * Why a landing was cancelled, in words: a withdrawal, the landing process's
 * own signal or failure (command-entry's CloseReason), or an error's message.
 */
export function cancelReason(reason: unknown): string {
  if (reason instanceof WithdrawalRequested) return reason.message;
  if (reason instanceof Error) return reason.message;
  if (reason && typeof reason === "object" && "kind" in reason) {
    const close = reason as { kind: unknown; signal?: unknown; error?: unknown };
    if (close.kind === "signal") return `the landing process received ${String(close.signal)}`;
    if (close.kind === "failure") return `the landing process failed${close.error === undefined ? "" : `: ${close.error instanceof Error ? close.error.message : String(close.error)}`}`;
  }
  if (typeof reason === "string") return reason;
  try { return JSON.stringify(reason) ?? String(reason); } catch { return String(reason); }
}

/** The workers a landing build is sized by: the gate's build step's, its row's slots. */

/**
 * The environment a landing run starts from: the launcher's host
 * capabilities, never another run's context. A landing check started inside
 * a gate step -- this file's own tests, in the tooling step -- would otherwise
 * be read as that gate re-entering itself and inherit its owned policy:
 * that gate's NTS_GATE_FAIL_FAST stops the other steps after one fails.
 */
export function launcherEnvironment(env: NodeJS.ProcessEnv = process.env): NodeJS.ProcessEnv {
  const own = { ...env };
  if (own[ENVIRONMENT_CONTEXT]) delete own[FIXTURE_DEPENDENCY_CACHE];
  delete own[ENVIRONMENT_CONTEXT];
  delete own[ENVIRONMENT_EXPERIMENT];
  delete own[ACCEPTED_BASE];
  return own;
}

/** The run's rank, for memory and CPU alike (gate/ranks.ts): the service's landings', or the caller's (`check.ts rerun` names an agent's). */
const runRank = (options: Pick<RunOptions, "priority">): Priority => options.priority ?? "landing";

type RunFiles = {
  mkdirSync(path: string, options: { recursive: true }): void;
  existsSync(path: string): boolean;
  readFileSync(path: string): Buffer;
  readFileSync(path: string, encoding: "utf8"): string;
  readdirSync(path: string): string[];
  writeFileSync(path: string, text: string): void;
  appendFileSync(path: string, text: string): void;
  rmSync(path: string, options: { force: true }): void;
};

/** The observations and effects of a landing attempt, acquired by the entry point. */
export type LandingRunEffects = {
  host(env: NodeJS.ProcessEnv): Pick<HostObservations, "wallNow"> & Partial<Pick<HostObservations, "ownCgroup" | "cgroupText">>;
  /** Start the landing peak clock and return its stop function. */
  scheduleLandingPeak(sample: () => void): () => void;
  machineWidth(): number;
  files: RunFiles;
  toolchain(tree: string, launcher: NodeJS.ProcessEnv, installations?: string): ReturnType<typeof nodeToolchain>;
  environment: typeof gateEnvironmentError;
  reserve: typeof admitJob;
  disk: (env: NodeJS.ProcessEnv) => Pick<DiskCapacity, "admit">;
  /** Resolves once the user manager answers; past its bound, a named fault. */
  userManagerAnswers: (options: { signal?: AbortSignal }) => Promise<void>;
  command: typeof gateCommand;
  candidate: typeof candidateCommandAsync;
  instrument: typeof readStepInstrument;
  certifyGateDrain: typeof certifyGateDrain;
  pinCompiler?: typeof pinBinaries;
};

const runFiles: RunFiles = { mkdirSync, existsSync, readFileSync, readdirSync, writeFileSync, appendFileSync, rmSync };
export const liveLandingRunEffects: LandingRunEffects = {
  host: hostObservations,
  scheduleLandingPeak(sample) {
    // The gate runner samples every 250 ms as well. This clock spans
    // preparation, the gate and all retries.
    const clock = setInterval(sample, 250);
    clock.unref();
    return () => clearInterval(clock);
  },
  machineWidth: () => cpus().length,
  files: runFiles,
  toolchain: (tree, launcher, installations) => nodeToolchain(nodePin(tree), launcher, installations),
  environment: gateEnvironmentError,
  reserve: admitJob,
  disk: env => new DiskCapacity({ env }),
  userManagerAnswers,
  command: gateCommand,
  candidate: candidateCommandAsync,
  instrument: readStepInstrument,
  certifyGateDrain,
  pinCompiler: pinBinaries,
};

function measuredWholeLanding(steps: readonly string[], ran: Ran): boolean {
  if (ran.state !== "green" && ran.state !== "red") return false;
  const rows = new Map(ran.steps.map(row => [row.name, row]));
  return steps.every(name => {
    const row = rows.get(name);
    // For a doctests-only preparation failure the row names doctests, but
    // the selected gate step itself never ran.
    if (name === "doctests" && !rows.has("build") && row?.preparation?.verdict !== "PASS") return false;
    return row?.verdict === "PASS" || row?.verdict === "FAIL" || (row?.verdict === "SKIPPED" && row.accepted === true);
  });
}

export async function runLanding(options: RunOptions, effects: LandingRunEffects = liveLandingRunEffects): Promise<Ran> {
  const env = { ...options.env ?? process.env, ...options.owned };
  const host = effects.host(env);
  const lifetime=new RunLifetime(options.signal);
  let ran: Ran | undefined;
  let peak = 0;
  let missedSamples = 0;
  let firstSampleError: string | undefined;
  const { ownCgroup, cgroupText } = host;
  const sample = runRank(options) === "landing" && options.steps.length && ownCgroup && cgroupText ? () => {
    try { peak = Math.max(peak, parseUnreclaimed(cgroupText(rankGroup({ ownCgroup }, "landing"), "memory.stat"))); }
    catch (error) {
      missedSamples++;
      firstSampleError ??= error instanceof Error ? error.message : String(error);
    }
  } : undefined;
  let stopSampling: (() => void) | undefined;
  try {
    sample?.();
    if (sample) stopSampling = effects.scheduleLandingPeak(sample);
    ran = await runLandingOwned({ ...options, signal: lifetime.signal }, lifetime, effects, host);
    return ran;
  } finally {
    try {
      stopSampling?.();
      sample?.();
      if (firstSampleError !== undefined) {
        const log = join(options.run, "landing-peak.log");
        const diagnostic = `landing peak sampler failed (${missedSamples} missed, first error ${firstSampleError})`;
        try { effects.files.appendFileSync(log, `${diagnostic}\n`); }
        catch (error) { console.error(`${diagnostic}. Cannot write ${log} (${String(error)})`); }
      }
      if (peak > 0) recordRunPeak(lineDir(env), "landing", `landing ${options.run}`, peak, null,
        undefined, ran !== undefined && !lifetime.signal.aborted && measuredWholeLanding(options.steps, ran));
    } finally { lifetime.complete(); }
  }
}
async function runLandingOwned(options:RunOptions,lifetime:RunLifetime,effects:LandingRunEffects,clock:Pick<HostObservations,"wallNow">):Promise<Ran>{
  const {mkdirSync,existsSync,readFileSync,appendFileSync,writeFileSync}=effects.files;
  const started = clock.wallNow();
  const { tree, target, run } = options;
  const rustRecords=options.rustRecords===undefined?undefined:readRustRecordDecisions(options.rustRecords);
  mkdirSync(run, { recursive: true });
  if (options.inventoryPolicy) durableRecord(inventoryPolicyPath(run), options.inventoryPolicy);
  const results: StepResult[] = [];
  let contract: VerdictContract | undefined;
  let probeContract: (() => Promise<VerdictContract | undefined>) | undefined;
  const finish = (state: Ran["state"], message: string): Ran => {
    const ran: Ran = { state, message, run, steps: results, ...recordLines(run,effects.files), wall_s: (clock.wallNow() - started) / 1000,
      scopes: { interop: options.interop ?? null, doctests: options.doctests ?? null,
        ...(options.tooling && options.steps.includes("tooling") ? { tooling: options.tooling } : {}),
        ...(options.rust?.length && options.steps.includes("tests") ? { rust: [...options.rust] } : {}) },
      ...(rustRecords?{rustRecords}:{}),
      };
    return ran;
  };
  const execute=async():Promise<Ran>=>{
    options.signal?.throwIfAborted();
    let selected: ReturnType<typeof nodeToolchain>;
    try { selected=effects.toolchain(tree,launcherEnvironment(options.env),options.nodeInstallations); }
    catch(error) { return finish("held", String(error)); }
    const launcher=selected.env;
    const owned = {
      NTS_GATE_RUN_DIR: run, CARGO_TARGET_DIR: target, CARGO_INCREMENTAL: "1", NTS_TEST_PROFILE: PROFILE,
      NTS_BIN: join(target, PROFILE, "nts"), NTS_SUITE_BIN: join(target, PROFILE, "nts-suite"), NTS_CHECKERS: "1",
      ...(options.steps.includes('doctests')?{NTS_BUILD_DOCTESTS:'1',NTS_DOCTEST_PREPARATION:join(run,'doctest-build.json')}:{}),
      ...STANDING_GATE_POLICY,
      // The first red step ends the landing: the rest are cancelled, not waited for.
      // A dry run's tree checks run to the end instead, so one run names every red one.
      ...(options.failFast === false ? {} : { NTS_GATE_FAIL_FAST: "1" }),
      NTS_MEMORY_PRIORITY: runRank(options),
      // The scopes the rules narrowed a step to: the touched crates' doc tests, the interop projects a change reaches.
      ...(options.doctests && options.steps.includes("doctests") ? { NTS_DOCTEST_CRATES: options.doctests } : {}),
      ...(options.interop && options.steps.includes("interop") ? { NTS_INTEROP_PROJECTS: options.interop } : {}),
      ...(options.tooling?.files?.length && options.steps.includes("tooling") ? { NTS_TOOLING_FILES: options.tooling.files.join("\n") } : {}),
      ...(options.tooling?.deferred.length && options.steps.includes("tooling") ? { NTS_TOOLING_DEFERRED: options.tooling.deferred.join("\n") } : {}),
      ...(options.rust?.length && options.steps.includes("tests") ? { NTS_RUST_TARGETS: options.rust.join("\n") } : {}),
      // A stuck step holds the queue for minutes, not the hour the full check allows.
      ...(options.ceiling !== undefined ? { NTS_GATE_STEP_CEILING_S: String(options.ceiling) } : {}),
      ...options.owned,
      ...(options.acceptedBase === undefined ? {} : { [ACCEPTED_BASE]: options.acceptedBase }),
      ...(options.inventoryPolicy ? { [INVENTORY_POLICY]: inventoryPolicyPath(run) } : {}),
    };
    if (options.rustTestReceipts && options.steps.includes("tests")) {
      const file = historyFile({ ...launcher, ...owned }, tree);
      const scheduling = readCostHistory(file);
      const warning = scheduling.invalidHistory ?? scheduling.unsupportedVersion?.message ??
        (!scheduling.rustTestArchiveSeeded
          ? writeCostHistory(file, { seedRustTestCharges: rustTestChargeReceipts(dirname(run), options.rustTestReceipts(), readFileSync) })
          : undefined);
      if (warning) appendFileSync(join(run, "scheduling-history.log"), warning + "\n");
    }
    probeContract = async () => {
      const helper = join(tree, "tooling/gate/verdict-contract.ts");
      if (!existsSync(helper)) return undefined;
      const file = join(run, "verdict-contract.json");
      try {
        const result = await runCandidate(options,effects,selected.node, {
          tree, run: join(run, "contract"), owned, discardTemporary: true,
          command: [selected.node, helper, file],
        }, launcher);
        if (result.error || result.signal || result.status !== 0) throw Error(result.error?.message ?? result.signal ?? result.stderr ?? 'candidate left no result');
        const value: unknown = JSON.parse(readFileSync(file, "utf8"));
        if (!validContract(value)) throw Error("candidate wrote an invalid verdict contract");
        return value;
      } catch (error) {
        options.signal?.throwIfAborted();
        appendFileSync(join(run, "verdict-contract.log"), String(error) + "\n");
        return undefined;
      }
    };
    contract = await probeContract();
    const rest = options.steps.filter(step => step !== "build");
    let environment: string | null;
    try { environment = rest.length ? effects.environment(tree, rest, options.interop ?? null, launcher) : null; }
    catch (error) { return finish("held", `the tree's gate could not say what its steps need: ${(error as Error).message}`); }
    if (environment) return finish("held", `environment: ${environment}`);

    // **The build is a job of its own in the machine's line** (landing-build),
    // which ends before the gate run starts; the build runs inside it.
    let hold: JobAdmission | undefined,drain:Promise<void>|undefined,primary:{error:unknown}|undefined;
    let compilerPin: BinaryPin | undefined;
    const preparationName=options.steps.includes('build')?'build':'doctests';
    let doctestPreparation:StepResult['preparation'];
    const closeBuildHold=()=>drain??=(async()=>{
      const errors:unknown[]=[];
      try{hold?.release();}catch(error){errors.push(error);}
      try{await hold?.closed;}catch(error){errors.push(error);}
      if(errors.length===1)throw errors[0];
      if(errors.length)throw new AggregateError(errors,'landing build admission failed to drain');
    })();
    try {
      if (options.steps.includes("build")||options.steps.includes('doctests')) {
        const log = preparationLog(options,1);
        try {
          hold = await effects.reserve({ key: "landing-build", what: `landing build of ${options.commit.slice(0, 12)}` },
            { env: { ...launcher, ...owned },signal:options.signal, report: line => appendFileSync(log, `${line}\n`) });
          lifetime.move();
        } catch (error) {
          options.signal?.throwIfAborted();
          appendFileSync(log, `${String(error)}\n`);
          const reason = `the machine's line did not admit it: ${(error as Error).message}`;
          results.push({ name: preparationName, verdict: "INSTRUMENT", reason, log });
          for (const step of rest.filter(step=>step!==preparationName)) results.push({ name: step, verdict: "NOT RUN", needs: preparationName, reason: `needs ${preparationName} preparation, which is INSTRUMENT` });
          return finish("held", `${preparationName}: ${reason}`);
        }
        let diskFullRetried = false, managerRetried = false;
        for (let attempt = 1; ; attempt++) {
          options.signal?.throwIfAborted();
          const built = await buildCompiler(options, effects, selected.node, launcher, { ...owned, ...hold.env }, attempt);
          if (built.verdict === "INSTRUMENT" && built.instrument?.kind === "disk-full") {
            if (diskFullRetried) Object.assign(built, secondDiskFull(built));
            else { diskFullRetried = true; await readmitDisk(options, effects, launcher, owned, [preparationName]); continue; }
          } else if (built.verdict === "INSTRUMENT" && built.instrument?.kind === "user-manager") {
            if (managerRetried) built.reason = `the user manager did not answer twice: ${built.reason ?? "user-manager"}`;
            else {
              managerRetried = true;
              const silent = await managerAnswers(options, effects, [preparationName]);
              if (!silent) continue;
              built.reason = `${built.reason ?? "user-manager"}; ${silent}`;
            }
          } else if (built.verdict === "INSTRUMENT" && (!built.instrument||instrumentPolicy(built.instrument.kind)?.disposition==='retry') && attempt < (options.attempts ?? 3)) continue;
          if(built.verdict==='PASS'&&preparationName==='doctests'){
            const {name:_name,binaries:_binaries,...evidence}=built;doctestPreparation=evidence;
          }else results.push(built);
          if (built.verdict === "PASS") break;
          for (const step of rest.filter(step=>step!==preparationName)) results.push({ name: step, verdict: "NOT RUN", needs: preparationName, reason: `needs ${preparationName} preparation, which is ${built.verdict}` });
          return built.verdict === "FAIL" ? finish("red", `${preparationName} FAIL; log ${built.log}`) : finish("held", `${preparationName}: ${built.reason}`);
        }
      }
      // The build's job ends here: the gate run's steps start in the line themselves.
      await closeBuildHold();
      if (!rest.length) return finish("green", "green");
      let stepOwned: Record<string,string> = owned;
      const build = results.find(row => row.name === "build" && row.verdict === "PASS");
      if (build && effects.pinCompiler) {
        try {
          const hash = build.binaries?.nts;
          if (!hash) throw Error("the build recorded no nts digest");
          const pinHost = hostObservations({ ...launcher, ...owned });
          compilerPin = effects.pinCompiler({
            root: gateBinaryPinRoot(hostEnvironment(launcher)), hash, run,
            binaries: gateBinarySources(owned.NTS_BIN, owned.NTS_SUITE_BIN),
            now: () => pinHost.now(), wallNow: () => pinHost.wallNow(),
          });
          for (const [member, digest] of Object.entries(build.binaries ?? {})) {
            if (digest && compilerPin.members[member] !== digest) throw Error(member + " changed after the build");
          }
          const receipt: PreparedCompiler = { version: 1, pinned: compilerPin.paths.nts!, sha256: hash,
            pin_lock: compilerPin.timing,
            bundle: { sha256: compilerPin.bundleSha256, members: compilerPin.members } };
          stepOwned = { ...owned, [PREPARED_COMPILER]: JSON.stringify(receipt) };
        } catch (error) {
          options.signal?.throwIfAborted();
          const reason = "prepared compiler handoff: " + String(error);
          for (const step of rest) results.push({ name: step, verdict: "NOT RUN", reason });
          return finish("held", reason);
        }
      }
      const ran=await finishSteps(options, effects, selected.node, launcher, stepOwned, rest, results, finish);
      const doctests=results.find(row=>row.name==='doctests');
      if(doctests&&doctestPreparation)doctests.preparation=doctestPreparation;
      return ran;
    } catch(error){primary={error};throw error;}
    finally {
      try{try{compilerPin?.release();}finally{await closeBuildHold();}}
      catch(error){if(primary!==undefined&&primary.error!==error)throw new AggregateError([primary.error,error],'landing failed and its preparation failed to drain');throw error;}
    }
  };
  let ran:Ran;
  try{ran=await execute();}
  catch(error){
    if(!options.signal?.aborted)throw error;
    ran=finish(options.signal.reason instanceof WithdrawalRequested?'cancelled':'held',`cancelled and drained: ${cancelReason(options.signal.reason)}`);
  }
  let completed:VerdictContract|undefined;
  try{
    options.signal?.throwIfAborted();
    completed=ran.state==='green'&&contract?await probeContract?.():undefined;
  }catch(error){
    if(!options.signal?.aborted)throw error;
    ran=finish(options.signal.reason instanceof WithdrawalRequested?'cancelled':'held',`cancelled and drained: ${cancelReason(options.signal.reason)}`);
  }
  if(ran.state==='green'&&contract&&completed?.identity!==contract.identity){
    appendFileSync(join(run,'verdict-contract.log'),'landing verdict contract changed or became unavailable during the check\n');
    contract=undefined;
  }
  if(ran.state==='green'&&contract){ran.contract=contract;ran.binaries=results.find(row=>row.name==='build')?.binaries??results.find(row=>row.binaries)?.binaries??{};}
  const lines=recordLines(run,effects.files);ran.pending=lines.pending;ran.refresh=lines.refresh;ran.wall_s=(clock.wallNow()-started)/1000;
  writeFileSync(join(run,'landing.json'),JSON.stringify(ran,null,2)+'\n');
  return ran;
}

/**
 * The steps after the build, run again, alone, while memory pressure kept
 * some from measuring. The first run takes over `hold`, the build's
 * reservation (or, with nothing to build, the selection's); a run that did
 * not take it over never needs it again.
 */
async function finishSteps(options: RunOptions, effects: LandingRunEffects, node: string, launcher: NodeJS.ProcessEnv, owned: Record<string, string>, rest: readonly string[],
  results: StepResult[], finish: (state: Ran["state"], message: string) => Ran): Promise<Ran> {
  const rows = new Map<string, StepResult>();
  const diskFull = new Set<string>(), unanswered = new Set<string>();
  let pending = [...rest];
  for (let attempt = 1; pending.length; attempt++) {
    options.signal?.throwIfAborted();
    const dir = attempt === 1 ? options.run : join(options.run, `attempt-${attempt}`);
    const measured = await runSteps(options, effects, node, launcher, { ...owned, NTS_GATE_RUN_DIR: dir, NTS_GATE_STEPS: pending.join(" ") }, dir, pending);
    for (const row of measured.rows ?? []) rows.set(row.name, { ...row, ...(attempt > 1 ? { attempt } : {}) });
    if ("held" in measured) {
      if (!measured.rows) for (const step of pending) rows.set(step, { name: step, verdict: "NOT RUN", reason: measured.held });
      results.push(...rest.map(step => rows.get(step)!));
      return finish("held", measured.held);
    }
    // The first disk-full runs again once; a second is held by name, or takes its real verdict.
    for (const row of measured.rows) if (row.instrument?.kind === "disk-full" && diskFull.has(row.name)) rows.set(row.name, { ...rows.get(row.name)!, ...secondDiskFull(row) });
    // The second user-manager result: held by name, never retried again.
    for (const row of measured.rows) if (row.instrument?.kind === "user-manager" && unanswered.has(row.name))
      rows.set(row.name, { ...rows.get(row.name)!, reason: `the user manager did not answer twice: ${row.reason ?? "user-manager"}` });
    const retry = measured.rows.filter(row => row.verdict === "INSTRUMENT" && instrumentPolicy(row.instrument?.kind, row.instrument?.completedFailures)?.disposition === "retry"
      && !(row.instrument?.kind === "disk-full" && diskFull.has(row.name)) && !(row.instrument?.kind === "user-manager" && unanswered.has(row.name)));
    if (retry.length && attempt >= (options.attempts ?? 3)) break;
    const full = retry.filter(row => row.instrument?.kind === "disk-full").map(row => row.name);
    for (const name of full) diskFull.add(name);
    const manager = retry.filter(row => row.instrument?.kind === "user-manager").map(row => row.name);
    for (const name of manager) unanswered.add(name);
    const pressured = retry.filter(row => row.instrument?.kind !== "disk-full" && row.instrument?.kind !== "user-manager").map(row => row.name);
    if (pressured.length) options.hold?.(`memory pressure kept ${pressured.join(" ")} from measuring: they run again once memory allows`);
    if (full.length) await readmitDisk(options, effects, launcher, owned, full);
    pending = retry.map(row => row.name);
    if (manager.length) {
      const silent = await managerAnswers(options, effects, manager);
      if (silent) {
        // Past the bound: those steps stay unmeasured, held by the wait's own name.
        for (const name of manager) rows.set(name, { ...rows.get(name)!, reason: `${rows.get(name)!.reason ?? "user-manager"}; ${silent}` });
        pending = pending.filter(name => !manager.includes(name));
      }
    }
  }
  results.push(...rest.map(step => rows.get(step) ?? { name: step, verdict: "NOT RUN" as const, reason: "the runner did not report it" }));
  const failed = results.filter(r => r.verdict === "FAIL" || (r.verdict === "SKIPPED" && !r.accepted));
  const cancelled = results.filter(r => r.verdict === "NOT RUN" && r.cancelledBy);
  if (failed.length) {
    // The first red step and its log first: the one-line views show the start,
    // and where its first diagnostic is when its reason names one (step-result.ts).
    const [first, ...others] = failed;
    const where = failurePlace(first!.reason);
    return finish("red", [`${first!.name} ${first!.verdict}${where ? ` at ${where}` : ""}; log ${first!.log ?? options.run}`,
      ...(others.length ? [`also ${others.map(r => `${r.name} ${r.verdict}`).join(", ")}`] : []),
      ...(cancelled.length ? [`cancelled ${cancelled.length} step(s): ${cancelled.map(r => r.name).join(" ")}`] : []),
      `logs ${options.run}`].join("; "));
  }
  const unfinished = results.filter(r => r.verdict !== "PASS" && !(r.verdict === "SKIPPED" && r.accepted));
  if (unfinished.length) return finish("held", unfinished.map(r => `${r.name} ${r.verdict}: ${r.reason ?? "did not finish"}`).join("; "));
  return finish("green", "green");
}

/**
 * One build of the compiler, inside the landing's reservation, which `owned`
 * names. That reservation is what this tree's earlier landing builds held, in
 * its target's history, and the build's peak joins them as it is released.
 * Never measured, it sizes as the gate's build step does, at the build row's
 * width: not one share per cargo job, which for 24 jobs would be the whole
 * machine. The first build's log follows what the reservation said while it
 * waited.
 */
async function buildCompiler(options: RunOptions, effects: LandingRunEffects, node: string, launcher: NodeJS.ProcessEnv, owned: Record<string, string>, attempt: number): Promise<StepResult> {
  try{
    await effects.disk({...launcher,...owned}).admit(options.target,`landing build of ${options.commit.slice(0,12)}`,
      {signal:options.signal,report:line=>effects.files.appendFileSync(preparationLog(options,attempt),line+'\n')});
    return await buildCompilerAdmitted(options,effects,node,launcher,owned,attempt);
  }catch(error){options.signal?.throwIfAborted();return {name:options.steps.includes('build')?'build':'doctests',verdict:'INSTRUMENT',reason:String(error),log:preparationLog(options,attempt)};}
}
/** A step disk-full again after its one retry: held by name when an errno
 * said so; when only its output did, the verdict it failed with. */
function secondDiskFull(row: StepResult): Pick<StepResult, "verdict" | "reason"> {
  const failed = textOnlyDiskFull(row.instrument);
  if (failed) return { verdict: failed.verdict, reason: `${failed.reason}; disk full again after one retry` };
  return { verdict: row.verdict, reason: `disk full twice: ${row.reason ?? "ENOSPC"}` };
}
/** Before a disk-full step runs again: its filesystem admits by statfs,
 * reclaiming and waiting while it is below its floor. */
async function readmitDisk(options: RunOptions, effects: LandingRunEffects, launcher: NodeJS.ProcessEnv, owned: Record<string, string>, steps: readonly string[]): Promise<void> {
  options.hold?.(`disk full (ENOSPC) in ${steps.join(" ")}: they run again once, when the disk admits again`);
  await effects.disk({...launcher,...owned}).admit(options.target,`landing rerun of ${steps.join(" ")} after a full disk`,
    {signal:options.signal,report:line=>effects.files.appendFileSync(join(options.run,'disk.log'),line+'\n')});
}
/** Before a step the user manager did not answer for runs again: the
 * manager answers a liveness call within its bound (user-manager.ts's
 * USER_MANAGER_LIVENESS_BOUND_MS). Undefined once it answers; past the
 * bound, the wait's named fault, which holds those steps. */
async function managerAnswers(options: RunOptions, effects: LandingRunEffects, steps: readonly string[]): Promise<string | undefined> {
  options.hold?.(`the user manager did not answer for ${steps.join(" ")}: they run again once, when it answers`);
  try { await effects.userManagerAnswers({ signal: options.signal }); return; }
  catch (error) { options.signal?.throwIfAborted(); return `before running again: ${error instanceof Error ? error.message : String(error)}`; }
}
function preparationLog(options:RunOptions,attempt:number):string{
  const name=options.steps.includes('build')?'build':'doctest-preparation';
  return join(options.run,`${name}${attempt===1?'':'-'+attempt}.log`);
}
async function buildCompilerAdmitted(options: RunOptions, effects: LandingRunEffects, node: string, launcher: NodeJS.ProcessEnv, owned: Record<string, string>, attempt: number): Promise<StepResult> {
  const {existsSync,rmSync,appendFileSync,readFileSync}=effects.files;
  const compilerSelected=options.steps.includes('build'),name=compilerSelected?'build':'doctests';
  const log = preparationLog(options,attempt), time = `${log}.time`, instrumentFile = `${log}.instrument.json`;
  // The run's slots, as the gate sizes itself: the steps after it get the same.
  const slots = machineBudget(effects.machineWidth()).slots;
  const command = options.build ?? [node, join(options.tree,relative(fileURLToPath(SOURCE_ROOT),fileURLToPath(BUILD_OWNER))), "--profile", PROFILE,
    ...(options.steps.includes('build')?[]:['--no-compiler'])];
  const timed = existsSync("/usr/bin/time") ? ["/usr/bin/time", "-f", "%e %U %S %M", "-o", time, ...command] : [...command];
  const launch = effects.command(timed[0]!, timed.slice(1), { rank: runRank(options), env: launcher });
  // The gate runner's step-result protocol (run.mjs): the build owner publishes
  // a typed instrument failure (a disk refusal, a setup fault) there, and it
  // is the build's verdict whatever the exit status says. The owner classifies
  // its own Cargo's end as the gate's build step reads it: a compile error
  // publishes nothing and stays FAIL; a Cargo killed by a signal is
  // tooling-setup, held for a person, since a signal alone is no measured
  // memory pressure. Only the owner's own death by a signal is retried below.
  rmSync(instrumentFile,{force:true});
  const step={NTS_GATE_STEP:name,NTS_GATE_STEP_ATTEMPT:String(attempt),NTS_GATE_STEP_RESULT:instrumentFile};
  const r = await runCandidate(options,effects,node, { tree: options.tree, run: options.run, owned:{...owned,CARGO_BUILD_JOBS:String(slots),...step}, command: [launch.command, ...launch.args] }, launcher,false,log);
  appendFileSync(log, `${r.stdout ?? ""}${r.stderr ?? ""}`);
  let cpu: number | undefined, wall: number | undefined;
  try {
    const [e, u, s] = readFileSync(time, "utf8").trim().split("\n").pop()!.split(" ").map(Number);
    if ([e, u, s].every(Number.isFinite)) { wall = e; cpu = u! + s!; }
  } catch { /* unmeasured */ }
  const measured = { ...(cpu !== undefined ? { cpu,cpu_measure:GNU_CPU_MEASURE } : {}), ...(wall !== undefined ? { wall } : {}), log };
  let instrument:ReturnType<typeof readStepInstrument>;
  try{instrument=effects.instrument(instrumentFile,step.NTS_GATE_STEP,step.NTS_GATE_STEP_ATTEMPT);}
  catch(error){return {name,verdict:'INSTRUMENT',reason:`the build's instrument result was unreadable: ${String(error)}`,...measured};}
  if(instrument)return {name,verdict:instrument.verdict,reason:instrument.reason,...measured,
    instrument:{kind:instrument.kind,verdict:instrument.verdict}};
  // Killed rather than failed: the machine's doing (an OOM kill), not the change's.
  if (r.error || r.signal) return { name, verdict: "INSTRUMENT", reason: `the build was ${r.signal ? `killed by ${r.signal}` : `not started: ${r.error?.message}`}`, ...measured };
  if (r.status !== 0) {
    const failed = { verdict: "FAIL" as const, reason: `exit ${r.status}` }, full = diskFullFromOutput(`${r.stdout ?? ""}${r.stderr ?? ""}`, failed);
    return full ? { name, verdict: full.verdict, reason: full.reason, ...measured, instrument: full } : { name, ...failed, ...measured };
  }
  const binaries = compilerSelected?Object.fromEntries(["nts", "nts-suite"].map(name => {
    let hash: string | null = null;
    try { hash = createHash("sha256").update(readFileSync(join(options.target, PROFILE, name))).digest("hex"); }
    catch { /* A fixture's build may provide only one executable. */ }
    return [name, hash];
  })):undefined;
  return { name, verdict: "PASS", ...measured, ...(binaries?{binaries}:{}) };
}

/**
 * What interrupted a gate run, from its summary. Fail-fast's own stop is a
 * verdict: a step ran to its end and FAILed (a step the stop killed is NOT
 * RUN, never FAIL). Any other interruption -- a signal, which a withdrawal
 * delivers, or a later signal during fail-fast's drain, which replaces its
 * reason -- holds the run, whatever FAILed before it. A required report
 * failure holds independently of the stop and keeps its cancellation evidence.
 */
export function gateInterruption(summary: Pick<Summary, "interrupted" | "fail_fast" | "fail_fast_step" | "report_failure"> & { steps?: readonly { name: string; verdict: string }[] }):
  { state: "none" } | { state: "fail-fast"; first?: string } | { state: "held"; reason: string } | { state: "report-failure"; reason: string; first?: string } {
  const failFast = summary.fail_fast === true && summary.interrupted === FAIL_FAST_STOP;
  const failed = failFast ? summary.steps?.filter(row => row.verdict === "FAIL") ?? [] : [];
  // Older summaries prove the trigger only if a single step failed.
  const first = summary.fail_fast_step === undefined && failed.length === 1 ? failed[0]!.name
    : failed.find(row => row.name === summary.fail_fast_step)?.name;
  const attribution = first ? { first } : {};
  if (summary.report_failure != null) return { state: "report-failure", reason: cancelReason(summary.report_failure), ...attribution };
  if (summary.interrupted == null) return { state: "none" };
  if (failFast) return failed.length ? { state: "fail-fast", ...attribution } : { state: "held", reason: "the run was stopped by fail-fast with no step FAIL" };
  return { state: "held", reason: `the run was interrupted: ${cancelReason(summary.interrupted)}` };
}

type Summary = { identities?: { commit?: string | null; nts?: { sha256?: string | null }; nts_suite?: { sha256?: string | null } };
  interrupted?: unknown; fail_fast?: boolean; fail_fast_step?: unknown; report_failure?: unknown; environment?: { canonical?: boolean }; steps?: StepResult[];scope_cleanup?:{state:string};diagnostics?:{state:string} };

type ArchivedTests = StepResult & {
  exit?: unknown; signal?: unknown; slots?: number;
  scope?: { populated?: unknown };
  memory?: { peak_bytes?: unknown };
  test_units?: {
    forecast?: { width?: unknown; units?: { name?: unknown }[] };
    observed?: { width?: { planned?: unknown; achieved?: unknown } };
  };
};
type ArchivedSummary = Summary & {
  schema?: unknown; verdict?: unknown; scope_execution?: unknown;
  identities?: { dirty?: unknown }; steps?: ArchivedTests[];
};

function archivedTestCharge(run: string, row: ArchivedTests): RustTestCharge | undefined {
  if (row.verdict !== "PASS" || row.exit !== 0 || row.signal !== null || row.scope?.populated !== 0 ||
      typeof row.slots !== "number" || !Number.isSafeInteger(row.slots) || row.slots < 1) return;
  const forecast = row.test_units?.forecast;
  if (!Array.isArray(forecast?.units)) return;
  const names = forecast.units.map(unit => unit?.name);
  if (names.some(name => typeof name !== "string") || new Set(names).size !== names.length ||
      !names.includes(RUST_TEST_COMMON) || !names.includes(RUST_TEST_NATIVE)) return;
  const targets = names.filter(name => name !== RUST_TEST_COMMON && name !== RUST_TEST_NATIVE) as string[];
  const width = Math.min(row.slots, targets.length);
  const achieved = row.test_units?.observed?.width?.achieved;
  if (forecast.width !== width || row.test_units?.observed?.width?.planned !== width ||
      typeof achieved !== "number" || !Number.isSafeInteger(achieved) || achieved < 1 || achieved > width) return;
  const charge = { run, targets: targets.sort(), width, peak: row.memory?.peak_bytes, forecast: null, train: true };
  return rustTestCharge(charge) ? charge : undefined;
}

/** Match the archive to the service's exact checked commit. The final tip
 * can include an inventory commit published after checks on its parent. */
export function rustTestChargeReceipts(runs: string, answers: readonly Result[],
  readText: (path: string, encoding: "utf8") => string): RustTestCharge[] {
  const charges: RustTestCharge[] = [];
  for (const answer of answers.slice(-20)) {
    if (answer.state !== "landed" || typeof answer.run !== "string" ||
        !Array.isArray(answer.landing) || !answer.landing.includes("tests")) continue;
    const name = basename(answer.run);
    if (!/^[0-9a-f]{12}-[0-9]+$/.test(name) || answer.run !== join(runs, name)) continue;
    const commits = Array.isArray(answer.commits) ? answer.commits : [];
    const candidates = [...new Set([answer.tip, ...commits])]
      .filter(sha => typeof sha === "string" && /^[0-9a-f]{40}$/.test(sha) && sha.startsWith(name.slice(0, 12)));
    const [checked] = candidates;
    if (!checked || candidates.length !== 1) continue;
    try {
      const landing = JSON.parse(readText(join(answer.run, "landing.json"), "utf8")) as Ran;
      if (landing.run !== answer.run || landing.state !== "green") continue;
      const accepted = (landing.steps as ArchivedTests[]).find(row => row.name === "tests");
      if (!accepted) continue;
      const attempt = accepted.attempt;
      if (attempt !== undefined && (!Number.isSafeInteger(attempt) || attempt < 2)) continue;
      const run = attempt === undefined ? answer.run : join(answer.run, `attempt-${attempt}`);
      const summary = JSON.parse(readText(join(run, "summary.json"), "utf8")) as ArchivedSummary;
      // A healthy tests row survives a retry of some other step, even
      // when the summary of the original attempt was red.
      if (summary.schema !== 1 || (summary.verdict !== "green" && summary.verdict !== "red") ||
          summary.identities?.commit !== checked || summary.identities.dirty !== 0 || summary.environment?.canonical !== true ||
          summary.interrupted !== null || summary.scope_execution !== true || summary.scope_cleanup?.state !== "complete") continue;
      const step = (summary.steps as ArchivedTests[] | undefined)?.find(row => row.name === "tests");
      if (!step) continue;
      const charge = archivedTestCharge(run, step);
      if (charge && JSON.stringify(charge) === JSON.stringify(archivedTestCharge(run, accepted))) charges.push(charge);
    } catch { /* Missing, pruned or invalid receipts do not train. */ }
  }
  return charges;
}

async function runSteps(options: RunOptions, effects: LandingRunEffects, node: string, launcher: NodeJS.ProcessEnv, owned: Record<string, string>, dir: string, steps: readonly string[]): Promise<{ rows: StepResult[] } | { held: string; rows?: StepResult[] }> {
  const {mkdirSync,writeFileSync,readFileSync}=effects.files;
  mkdirSync(dir, { recursive: true });
  const launch = effects.command("sh", [join(options.tree, "tooling/gate/all.sh")], { rank: runRank(options), env: launcher });
  const r = await runCandidate(options,effects,node, { tree: options.tree, run: dir, owned, command: [launch.command, ...launch.args] }, launcher,true,join(dir,'gate.log'));
  writeFileSync(join(dir, "gate.log"), `${r.stdout ?? ""}${r.stderr ?? ""}`);
  let summary: Summary;
  try { summary = JSON.parse(readFileSync(join(dir, "summary.json"), "utf8")) as Summary; }
  catch (error) { return { held: `the runner left no readable summary (${r.signal ?? `exit ${r.status}`}): ${String(error)}; see ${join(dir, "gate.log")}` }; }
  if (!Array.isArray(summary.steps)) return { held: `the summary lists no steps; see ${dir}` };
  if (summary.identities?.commit !== options.commit) return { held: `the summary names ${summary.identities?.commit ?? "no commit"}, not ${options.commit.slice(0, 12)}` };
  const interruption = gateInterruption(summary);
  if (interruption.state === "held") return { held: interruption.reason };
  if (summary.environment?.canonical !== true) return { held: "the run's environment was not canonical" };
  const rows = summary.steps.filter(row => steps.includes(row.name));
  if (interruption.state === "fail-fast" || interruption.state === "report-failure") {
    const first = interruption.first;
    // Only the rows the stop ended: a row NOT RUN for its own cause before it (`needs <d>, which is ...`) keeps that cause.
    if (first) for (const row of rows) if (row.verdict === "NOT RUN" && row.stopped === true) Object.assign(row, { cancelledBy: first, reason: `cancelled: ${first} FAIL` });
  }
  for (const step of steps) if (!rows.some(row => row.name === step)) rows.push({ name: step, verdict: "NOT RUN", reason: "the runner did not report it" });
  const binaries = options.steps.includes('build')&&summary.identities?.nts ? {
    nts: summary.identities.nts.sha256 ?? null, "nts-suite": summary.identities.nts_suite?.sha256 ?? null,
  } : undefined;
  return { rows: rows.map(row => ({ ...row, ...(row.log ? {} : { log: join(dir, `${row.name}.log`) }), ...(binaries ? { binaries } : {}) })),
    ...(interruption.state === "report-failure" ? { held: interruption.reason } : {}) };
}

/**
 * The lines a run's step logs print for the records, each once, as
 * tooling/records/pending.ts names them. `pending` holds each missing row and
 * accepted change: the rows written after landing. `refresh` holds each native
 * refresh request, which the full check answers after landing and which is no
 * pending row; a landing counts the two apart.
 */
export function recordLines(run: string, {readdirSync,readFileSync}: Pick<RunFiles,"readdirSync"|"readFileSync"> = runFiles): { pending: string[]; refresh: string[] } {
  const pending = new Set<string>(), refresh = new Set<string>();
  const visit = (dir: string, depth: number) => {
    let names: string[] = [];
    try { names = readdirSync(dir); } catch { return; }
    for (const name of names.sort()) {
      if (depth < 1 && /^attempt-\d+$/.test(name)) visit(join(dir, name), depth + 1);
      else if (name.endsWith(".log")) {
        try {
          for (const line of readFileSync(join(dir, name), "utf8").split("\n")) {
            if (isRefreshLine(line)) refresh.add(line.trim());
            else if (isListedLine(line)) pending.add(line.trim());
          }
        } catch { /* unreadable log */ }
      }
    }
  };
  visit(run, 0);
  return { pending: [...pending], refresh: [...refresh] };
}

/**
 * Remove a run's directory. A red run keeps its temporary directory, which
 * can hold read-only captured inputs (a sealed dependency tree): the run's own
 * directories get their write permission back first, never through a link,
 * and a directory another user owns is refused.
 */
export function removeRun(path: string): void {
  try { removable(path); } catch (error) { if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error; }
  rmSync(path, { recursive: true, force: true });
}
