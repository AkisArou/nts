import {CARGO_OWNER} from './cargo.ts';
import {gitArguments} from "./git-arguments/main.ts";
import {runAsCommand} from "../differential/command-entry/main.ts";
import {clippyTarget} from "./build-targets.ts";
// The inner loop: what a change owes before it is queued, run as fast as this
// machine allows -- the gate's own core commands, not look-alikes.
//
//   node tooling/gate/inner.ts                  main..HEAD, plus what is not committed
//   node tooling/gate/inner.ts --base <rev>     against another base
//   node tooling/gate/inner.ts --no-agree       the Rust half only
//   node tooling/gate/inner.ts --keep-going     every step, even past a red one
//
// # Why
//
// AGENTS.md asks for the gate's commands before a landing: `cargo fmt`, clippy
// over the workspace, the Rust runtime structure check, the gate's own
// `tests` step over the Rust test targets
// the landing's reach selection owes, with one checker per process, and
// `agree.mjs`. The targets are the landing's own: a crate list of inner's
// (the touched crates and the backends) missed tooling/cli's harness for a
// runtime/c change, which the landing's reach runs, and two landings went red
// in it (#1417).
// Release settings with one code generation unit and thin LTO made the tests
// alone take 30 to 45 minutes beside a gate (2026-10-22), which then built
// them again. Every route now runs the same tests in the `nts-dev` profile
// (Cargo.toml): optimized, incremental, with the gate test profile's overflow
// checks and debug assertions, so a change to one crate rebuilds
// that crate and what depends on it. It is not a gate and does not replace
// one; it is what makes the gate not the place a change is found to be red.
//
// # What it runs, in order, stopping at the first red, and at a stop
//
// 1. The landing's `rust-runtime-structure` check on the working tree.
// 2. `cargo fmt --check`, and `clang-format --dry-run -Werror` on any
//    runtime C the change edited.
// 3. `cargo clippy --workspace --all-targets -- -D warnings`.
// 4. Build this tree's `nts-dev` compiler, including with `--no-agree`.
// 5. The gate's `tests` step (tests.mjs, through `all.sh --call tests`) with
//    NTS_RUST_TARGETS from the landing's selection (inner-selection.ts) and
//    this tree's `nts-dev` compiler. The selection starts after the audit and
//    runs beside fmt, clippy and the build; a selection that fails or runs
//    past SELECTION_BOUND_MS runs every target, never fewer, and a change the
//    selection owes no `tests` step runs none, as at its landing.
// 6. `agree.mjs` on c, llvm and jvm, main's pinned compiler before and
//    this tree's `nts-dev` build after -- and with `NTS_RC=1` on c and llvm
//    when the change reaches the compiler or a runtime, since reference
//    counting is decided in core.
//
// Every heavy step waits its turn in the machine's line through admit.ts,
// registered under its `--key` for exactly as long as it runs, so the starts
// beside it count what its earlier runs in this tree held; it runs niced, off
// the measurement CPUs 4-5, in a slice capped at its MemoryMax, and a step
// the machine's OOM killer took runs once more (admit.ts).
//
// Every phase is a child of one PhaseSequence (phase-sequence.ts). A SIGTERM,
// SIGINT or SIGHUP -- `systemctl --user stop` of its unit, or Ctrl-C --
// starts no phase or admission after it, passes the same signal to the
// running phase (an admission still waiting withdraws its request), and the
// loop exits by that signal (143 for SIGTERM, 130 for SIGINT) once the phase
// has drained. `--keep-going` still requires a passing audit and build.
import { spawnSync } from "node:child_process";
import { existsSync, readFileSync, realpathSync } from "node:fs";
import { availableParallelism,constants,homedir } from "node:os";
import {gateEnvironment,sealOracleRun} from "./canonical-environment.ts";
import {finishRunTemporary} from "./run-temporary.ts";
import { join,relative } from "node:path";
import { fileURLToPath } from "node:url";
import {DiskCapacity} from './disk-capacity.ts';
import {randomUUID} from 'node:crypto';
import {assignOwnedValues} from './environment-values.ts';
import {testInvocation} from './test-profile.ts';
import {readStepInstrument,ToolingInstrumentError} from './step-result.ts';
import {owedRustTargets,rustTargetsValue} from './rust-target-reach.ts';
import type {InnerSelection} from './inner-selection.ts';
import {PhaseSequence,type PhaseResult} from './phase-sequence.ts';
import {registerCommandCloser} from '../differential/command-entry/main.ts';
import {ownUnit} from './scopes/bound-slice.ts';
import {userManager,userManagerFailure,UserBusUnreachableError,type UserManagerCommand} from './user-manager.ts';

const ROOT = realpathSync(join(fileURLToPath(import.meta.url), "../../.."));
let launchEnvironment:NodeJS.ProcessEnv=process.env;
/** How long the selection may run, admission wait included, before the
 * tests run every target instead. The landing's selection took 399 s on a
 * loaded machine (#1417). */
export const SELECTION_BOUND_MS = 30 * 60_000;

/** The Rust tests the tests phase runs: the selection's targets, or every
 * target with the reason when the selection did not answer. */
export type RustTests = { targets: string[] | "all" | null; failure?: string };

/**
 * A selection's answer file, read strictly: a missing, malformed or empty
 * answer is a failed selection, which runs every target. `null` (no `tests`
 * step owed) comes only from an answer the selection wrote.
 */
export function readSelection(read: () => string): RustTests {
  let answer: Partial<InnerSelection>;
  try { answer = JSON.parse(read()) as Partial<InnerSelection>; }
  catch (error) { return { targets: "all", failure: `no answer: ${String(error)}` }; }
  const targets = answer?.targets;
  if (targets === null || targets === "all") return { targets };
  // One target per entry: a blank or multi-line entry would vanish or split in NTS_RUST_TARGETS.
  if (!Array.isArray(targets) || targets.length === 0 || targets.some(target => typeof target !== "string" || !target || target.includes("\n"))) {
    return { targets: "all", failure: `an answer that names no targets: ${JSON.stringify(targets)}` };
  }
  try { owedRustTargets(targets.join("\n")); }
  catch (error) { return { targets: "all", failure: String(error) }; }
  return { targets };
}

/**
 * The runtime C a change edited that the gate's format step checks: the files
 * at `runtime/c`'s top level and in its `tests/`. A vendored tree below it
 * (`ffc/`, `zmij/`) is upstream's and outside the check.
 */
export function formattedRuntimeC(changed: readonly string[]): string[] {
  return changed.filter((path) => /^runtime\/c\/(tests\/)?[^/]+\.[ch]$/.test(path));
}

/** Whether a change can move what reference counting decides. */
export function reachesCounting(changed: readonly string[]): boolean {
  return changed.some((path) => path.startsWith("compiler/") || path.startsWith("runtime/"));
}

/** Every CPU this machine has, without the two kept for measurement. */
export function cpusOffMeasurement(count: number = availableParallelism()): string {
  return Array.from({ length: count }, (_, cpu) => cpu)
    .filter((cpu) => cpu !== 4 && cpu !== 5)
    .join(",");
}

/** A phase's status: its own, or 1 for one ended by a signal or never started. */
const statusOf = (result: PhaseResult): number => {
  if (result.error) console.error(`inner loop: ${String(result.error)}`);
  return result.status ?? 1;
};

function unitObservation(query: typeof userManager, unit: string, field: string, command: UserManagerCommand, args: readonly string[]): string {
  const result = query(command, args, {phase:"tooling-setup",timeoutMs:30_000});
  if ((result.error as NodeJS.ErrnoException | undefined)?.code === "ETIMEDOUT") {
    throw new UserBusUnreachableError("tooling-setup", `systemd user manager did not answer ${field} for ${unit}`);
  }
  if (result.error || result.status !== 0) {
    throw new ToolingInstrumentError("tooling-setup", `cannot read ${field} for ${unit}: ${userManagerFailure(result)}`);
  }
  return result.stdout;
}

export function unitKillSignal(unit: string | undefined, query = userManager): number | undefined {
  if (!unit) return undefined;
  const value = unitObservation(query, unit, "KillSignal", "systemctl", ["show", "--property=KillSignal", "--value", unit]).trim();
  const signal = Number(value);
  if (!/^\d+$/.test(value) || signal < 1 || signal > 127) {
    throw new ToolingInstrumentError("tooling-setup", `invalid KillSignal for ${unit}: ${JSON.stringify(value)}`);
  }
  return signal;
}

/** A queued stop remains visible while systemd drains the unit's bound scopes. */
export function unitStopRequested(unit: string | undefined, query = userManager): boolean {
  if (!unit) return false;
  const stdout = unitObservation(query, unit, "ListJobs", "busctl", ["--json=short", "call", "org.freedesktop.systemd1",
    "/org/freedesktop/systemd1", "org.freedesktop.systemd1.Manager", "ListJobs"]);
  const reply = JSON.parse(stdout) as {type?: unknown; data?: unknown} | null;
  if (reply?.type !== "a(usssoo)" || !Array.isArray(reply.data) || !Array.isArray(reply.data[0])) {
    throw new ToolingInstrumentError("tooling-setup", `invalid ListJobs response for ${unit}`);
  }
  return reply.data[0].some((job: unknown) => Array.isArray(job) && job[1] === unit && job[2] === "stop");
}

/** A phase's environment: the run's own, with the phase's owned values. */
function phaseEnvironment(env: NodeJS.ProcessEnv = {}): NodeJS.ProcessEnv {
  const child={...launchEnvironment};assignOwnedValues(child,env);
  return child;
}

type RunChild = (command: string, args: readonly string[], env?: NodeJS.ProcessEnv, capture?: boolean, cancel?: AbortSignal) => Promise<PhaseResult>;

function text(command: string, args: readonly string[]): string {
  const result = spawnSync(command, args, { cwd: ROOT, encoding: "utf8" });
  if (result.status !== 0) {
    throw new Error(`${command} ${args.join(" ")}: ${result.stderr.trim()}`);
  }
  return result.stdout;
}

const ADMIT = fileURLToPath(new URL("./admit.ts", import.meta.url));
const SELECTOR = fileURLToPath(new URL("./inner-selection.ts", import.meta.url));
const CLIPPY_OWNER = fileURLToPath(new URL("./clippy.ts", import.meta.url));
const RUST_RUNTIME_STRUCTURE = fileURLToPath(new URL("./rust-runtime-structure.ts", import.meta.url));

/** A heavy phase: its key in the tree's history, what it is, and its slice's MemoryMax. */
type Phase = { key: string; what: string; memoryMax: string };

/**
 * A heavy command: admitted by the machine's line under this phase's key;
 * niced, off CPUs 4-5, in the slice admit.ts gives it, capped at that
 * MemoryMax and at an agent's CPU rank.
 */
async function heavy(runChild: RunChild, phase: Phase, command: string, args: readonly string[], env: NodeJS.ProcessEnv = {}, cancel?: AbortSignal): Promise<number> {
  const invocation=command==="cargo"?[process.execPath,CARGO_OWNER,...args]:[command,...args];
  const bounded = ["nice", "-n", "19", "taskset", "-c", cpusOffMeasurement(), ...invocation];
  const receipt=join(launchEnvironment.TMPDIR!,'inner-'+randomUUID()+'.json'),attempt=randomUUID();
  const child={...env,NTS_GATE_STEP:phase.key,NTS_GATE_STEP_ATTEMPT:attempt,NTS_GATE_STEP_RESULT:receipt};
  const status=statusOf(await runChild(process.execPath, [ADMIT, "--key", phase.key,
    "--memory-max", phase.memoryMax, "--what", `inner loop: ${phase.what}`, "--", ...bounded], child, false, cancel));
  const instrument=readStepInstrument(receipt,phase.key,attempt);
  if(instrument)console.error(`inner loop: ${phase.what}: ${instrument.kind}: ${instrument.reason}`);
  return status;
}

function changedPaths(base: string): string[] {
  const committed = text("git",gitArguments( ["diff", "--name-only", `${base}...HEAD`]));
  const working = text("git",gitArguments( ["diff", "--name-only", "HEAD"]));
  const untracked = text("git",gitArguments( ["ls-files", "--others", "--exclude-standard"]));
  return [...new Set(`${committed}\n${working}\n${untracked}`.split("\n").filter(Boolean))].sort();
}

/**
 * The landing's Rust test selection for this tree's work, as a phase beside
 * the others: admitted under `inner-selection`, cancelled by `cancel` or past
 * SELECTION_BOUND_MS. Anything but a written answer runs every target.
 */
async function selectRustTests(runChild: RunChild, base: string, cancel: AbortController): Promise<RustTests> {
  const answer = join(launchEnvironment.TMPDIR!, `inner-selection-${randomUUID()}.json`);
  let late = false;
  const timer = setTimeout(() => { late = true; cancel.abort(); }, SELECTION_BOUND_MS);
  try {
    const status = await heavy(runChild, { key: "inner-selection", what: "the Rust test selection", memoryMax: "8G" },
      process.execPath, [SELECTOR, base, answer], {}, cancel.signal);
    if (late) return { targets: "all", failure: `it ran past ${SELECTION_BOUND_MS / 60_000} minutes` };
    if (status !== 0) return { targets: "all", failure: `it exited ${status}` };
    return readSelection(() => readFileSync(answer, "utf8"));
  } catch (error) { return { targets: "all", failure: String(error) }; }
  finally { clearTimeout(timer); }
}

type Step = { name: string; status: number; seconds: number; stopped?: boolean };

const USAGE = `node tooling/gate/inner.ts [--base <rev>] [--no-agree] [--keep-going]

Run the landing's Rust runtime structure check on the working tree, then fmt,
clippy, the gate's tests step over the Rust test targets the landing's selection owes,
and agree.mjs on four backends against <rev>'s pinned compiler (main).`;

async function main(argv: readonly string[],capacity:DiskCapacity): Promise<number> {
  const known = new Set(["--base", "--no-agree", "--keep-going", "--help"]);
  const unknown = argv.filter((arg, at) => arg.startsWith("-") && !known.has(arg) && argv[at - 1] !== "--base");
  if (argv.includes("--help") || unknown.length > 0) {
    if (unknown.length > 0) {
      console.log(`unknown: ${unknown.join(" ")}\n`);
    }
    console.log(USAGE);
    return unknown.length > 0 ? 2 : 0;
  }
  const at = argv.indexOf("--base");
  const asked = at >= 0 ? argv[at + 1] : "main";
  const base = text("git",gitArguments( ["rev-parse", "--verify", `${asked}^{commit}`])).trim();
  const agree = !argv.includes("--no-agree");
  const keepGoing = argv.includes("--keep-going");
  const changed = changedPaths(base);
  console.log(`inner loop over ${base}..HEAD: ${changed.length} path(s)`);

  const runtimeC = formattedRuntimeC(changed).filter((path) => existsSync(join(ROOT, path)));
  const nativeFrontend = changed.some((path) => /^(compiler\/frontend-ts(?:rs)?|compiler\/semantic-schema|third_party\/tsrs)\//.test(path) || /^(Cargo\.(toml|lock)|rust-toolchain\.toml)$/.test(path));
  // The compiler the build phase makes, where Cargo puts it: the test
  // profile owner's directory for this run's target directory and triple.
  const after = join(testInvocation("workspace", [], launchEnvironment, ROOT).profileDirectory, "nts");

  const unit = ownUnit();
  const killSignal = unitKillSignal(unit);
  const phases = new PhaseSequence("inner loop");
  let observedStop: number | undefined;
  const stopped = () => phases.stopped ? constants.signals[phases.stopped] : observedStop;
  const runChild: RunChild = async (command, args, env = {}, capture = false, cancel) => {
    // A stop already reconciled starts nothing, whichever phase asks: the
    // sequence's own check sees only the stops inner's handler has taken,
    // and a phase that resumes after a wait (the tests, after the selection
    // the unit's stop drained) would otherwise start its admission.
    if (stopped()) return { started: false, status: null, signal: null, stdout: "", stderr: "" };
    const invocation = command === "cargo" ? [process.execPath, CARGO_OWNER, ...args] : [command, ...args];
    const result = await phases.run(invocation[0]!, invocation.slice(1), { cwd: ROOT, env: phaseEnvironment(env), capture, ...(cancel ? { cancel } : {}) });
    // The unit may have stopped this group before inner's signal handler
    // runs. The group has drained. Reconcile before using even a clean exit
    // to start another child, including the admission after a pin.
    if (!stopped() && unitStopRequested(unit)) observedStop = killSignal;
    return result;
  };
  const run = async (command: string, args: readonly string[]) => statusOf(await runChild(command, args));
  const selectionCancel = new AbortController();
  let selection: Promise<RustTests> | undefined;
  try {
    // main's pinned compiler, once, for every agree run: pin.ts can build it,
    // in the run's own environment, as every phase runs.
    let before: string | undefined;
    const pinned = async (): Promise<string | undefined> => {
      if (before !== undefined) return before;
      const result = await runChild("node", ["tooling/conformance/pin.ts", base], {}, true);
      if (stopped()) return undefined;
      if (result.status !== 0) throw new Error(`node tooling/conformance/pin.ts ${base}: ${(result.error ? String(result.error) : result.stderr).trim()}`);
      return before = result.stdout.trim().split("\n").at(-1) ?? "";
    };
    const agreeRun = (backend: string, rc: string) => async () => {
      const compiler = await pinned();
      if (compiler === undefined) return 1;
      return heavy(runChild, { key: "inner-agree", what: "agree", memoryMax: "12G" }, "node", [relative(ROOT,fileURLToPath(new URL('../differential/agree.mjs',import.meta.url))), compiler, after, `--base=${base}`], {
        NTS_BACKEND: backend,
        NTS_RC: rc,
        NTS_AGREE_JOBS: "4",
        NTS_CHECKERS: "1",
      });
    };
    const agreeRuns: [string, string][] = [["c", "0"], ["llvm", "0"], ["jvm", "0"]];
    if (reachesCounting(changed)) agreeRuns.push(["c", "1"], ["llvm", "1"]);
    // Both the audit and the build must pass before later phases can run.
    const plan: { name: string; halts?: boolean; body: () => Promise<number> }[] = [
      { name: "rust-runtime-structure", halts: true, body: () => run(process.execPath, [RUST_RUNTIME_STRUCTURE, "--working-tree"]) },
      { name: "fmt", body: () => {
        selection = selectRustTests(runChild, base, selectionCancel);
        return run("cargo", ["fmt", "--check"]);
      } },
      ...(runtimeC.length === 0 ? [] : [{ name: "clang-format", body: () => run("clang-format", ["--style=file", "--dry-run", "-Werror", ...runtimeC]) }]),
      { name: "clippy", body: () => heavy(runChild, { key: "inner-clippy", what: "clippy", memoryMax: "14G" }, process.execPath, [CLIPPY_OWNER,"--cache"],{CARGO_TARGET_DIR:clippyTarget(launchEnvironment.CARGO_TARGET_DIR??join(ROOT,"target"))}) },
      { name: "build", halts: true, body: async () => {
        try { await capacity.admit(launchEnvironment.CARGO_TARGET_DIR??join(ROOT,'target'),'the inner loop compiler build',{signal:phases.signal}); }
        catch (error) { if (phases.stopped) return 1; throw error; }
        return heavy(runChild, { key: "inner-build", what: "the compiler", memoryMax: "14G" }, "cargo", ["build", "--profile", "nts-dev", "-p", "nts-cli"]);
      } },
      // The landing's tests step, as the landing runs it: the targets its
      // selection owes, every binary run even past a failure, its peak the
      // replay's eight binaries at once (the cli, jvm and c harnesses hold
      // 2-3.4 GiB each).
      { name: "tests", body: async () => {
        const owed = await selection!;
        if (stopped()) return 1;
        if (owed.failure) console.log(`inner loop: the Rust test selection failed (${owed.failure}); running every Rust test target`);
        if (owed.targets === null) { console.log("the landing's selection owes no Rust tests for this change"); return 0; }
        console.log(owed.targets === "all" ? "Rust test targets: every one" : `Rust test targets: ${owed.targets.length}, the landing's: ${owed.targets.join(" ")}`);
        return heavy(runChild, { key: "inner-tests", what: "the tests", memoryMax: "24G" }, "sh", ["tooling/gate/all.sh", "--call", "tests"],
          { NTS_CHECKERS: "1", NTS_BIN: after, NTS_RUST_TARGETS: rustTargetsValue(owed.targets) });
      } },
      // Native vendor integrity and complete reachable graphs over the corpus.
      ...(!nativeFrontend ? [] : [{ name: "frontend-tsrs", body: () => heavy(runChild, { key: "inner-frontend-tsrs", what: "native frontend checks", memoryMax: "16G" },
        "sh", ["tooling/gate/all.sh", "--call", "frontend-tsrs"], { NTS_CHECKERS: "1" }) }]),
      ...(!agree ? [] : agreeRuns.map(([backend, rc]) => ({ name: `agree ${backend}${rc === "1" ? " rc" : ""}`, body: agreeRun(backend, rc) }))),
    ];

    const steps: Step[] = [];
    const notStarted: string[] = [];
    let halted = false;
    for (const { name, halts, body } of plan) {
      if (stopped()) { notStarted.push(name); continue; }
      if (halted) break;
      const began = Date.now();
      console.log(`\n== ${name}`);
      const status = await body();
      steps.push({ name, status, seconds: Math.round((Date.now() - began) / 1000), ...(stopped() ? { stopped: true } : {}) });
      if (status !== 0 && (!keepGoing || halts)) halted = true;
    }

    console.log("\ninner loop summary");
    for (const { name, status, seconds, stopped } of steps) {
      console.log(`  ${stopped ? "STOPPED" : status === 0 ? "PASS" : "FAIL"}  ${name.padEnd(12)} ${String(seconds).padStart(5)}s`);
    }
    const signal = stopped();
    if (signal) {
      const name = Object.entries(constants.signals).find(([, number]) => number === signal)?.[0] ?? `signal ${signal}`;
      console.log(`stopped by ${name}${notStarted.length ? `; not started: ${notStarted.join(", ")}` : ""}`);
      return 128 + signal;
    }
    const red = steps.some((it) => it.status !== 0);
    console.log(red ? "red: fix it before queueing" : "green: queue it with node tooling/landing/check.ts <commit>");
    return red ? 1 : 0;
  } finally {
    // A loop that ended before its tests no longer needs the selection.
    selectionCancel.abort();
    await selection?.catch(() => undefined);
    phases.end();
  }
}

runAsCommand(import.meta.url,async()=>{
  const planned=gateEnvironment(process.env,{run:join(homedir(),'.cache/nts-inner',String(Date.now())+'-'+process.pid),standalone:!process.env.NTS_GATE_ENV_CONTEXT,oracleAdmissionContext:'gate'});
  let status=1,ended=()=>{};
  // A stop drains the running phase, then waits here for the run's own end,
  // which removes its temporary, before the oracle seal closes.
  const finished=new Promise<void>(done=>{ended=done;});
  try{
    const sealed=await sealOracleRun(planned);launchEnvironment=sealed.env;
    registerCommandCloser('inner loop run',{close:()=>finished});
    status=await main(process.argv.slice(2),new DiskCapacity({env:sealed.env}));
  }
  finally{try{finishRunTemporary(planned.temporary,planned.env.HOME!,status===0,{host:planned.observations});}finally{ended();}}
  process.exitCode=status;
},{realpath:true});
