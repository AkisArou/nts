import {CARGO_OWNER} from './cargo.ts';
import {gitArguments} from "./git-arguments/main.ts";
import {runAsCommand} from "../differential/command-entry/main.ts";
import {hostObservations} from "./host-observations.ts";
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
// over the workspace, the shared test owner over every crate touched and
// the three backends with one checker per process, and `agree.mjs`.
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
// 1. `cargo fmt --check`, and `clang-format --dry-run -Werror` on any
//    runtime C the change edited.
// 2. `cargo clippy --workspace --all-targets -- -D warnings`.
// 3. Build this tree's `nts-dev` compiler, including with `--no-agree`.
// 4. `test-profile.ts inner` (--no-fail-fast) over the touched crates
//    and the three backends, with the frontend compiled into this tree's binary.
// 5. `agree.mjs` on c, llvm and jvm, main's pinned compiler before and
//    this tree's `nts-dev` build after -- and with `NTS_RC=1` on c and llvm
//    when the change reaches the compiler or a runtime, since reference
//    counting is decided in core.
//
// Every heavy step waits its turn in the machine's memory ledger through
// admit.ts, for what its earlier runs in this tree held (`--key`), never more
// than its scope's MemoryMax, so it holds that reservation exactly as long as
// it runs and nothing between steps, and its peak sizes its next run; and it
// runs niced, off the measurement CPUs 4-5, in that capped scope.
//
// Every phase is a child of one PhaseSequence (phase-sequence.ts). A SIGTERM,
// SIGINT or SIGHUP -- `systemctl --user stop` of its unit, or Ctrl-C --
// starts no phase or admission after it, passes the same signal to the
// running phase (an admission still waiting withdraws its request), and the
// loop exits by that signal (143 for SIGTERM, 130 for SIGINT) once the phase
// has drained. `--keep-going` goes past a red phase, never past a stop.
import { spawnSync } from "node:child_process";
import { existsSync, realpathSync, writeFileSync, chmodSync } from "node:fs";
import { availableParallelism,homedir } from "node:os";
import {gateEnvironment,sealOracleRun} from "./canonical-environment.ts";
import {finishRunTemporary} from "./run-temporary.ts";
import { join,relative } from "node:path";
import { fileURLToPath } from "node:url";
import { machineMemory, parseBytes, SYSTEM_FLOOR_BYTES } from "./memory-ledger.ts";
import { defaultSlots } from "./budget.ts";
import {assertTestLayout} from './test-layout.ts';
import {DiskCapacity} from './disk-capacity.ts';
import {randomUUID} from 'node:crypto';
import {assignOwnedValues} from './environment-values.ts';
import {readStepInstrument} from './step-result.ts';
import {PhaseSequence,type PhaseResult} from './phase-sequence.ts';
import {registerCommandCloser} from '../differential/command-entry/main.ts';

const ROOT = realpathSync(join(fileURLToPath(import.meta.url), "../../.."));
let launchEnvironment:NodeJS.ProcessEnv=process.env;
const BACKENDS = ["nts-codegen-c", "nts-codegen-llvm", "nts-codegen-jvm"];

export type Package = { name: string; dir: string };

/**
 * The crates a set of changed paths touches: for each path, the package whose
 * directory is its longest prefix. A path in no package -- a fixture, a doc, a
 * script -- touches none.
 */
export function cratesTouched(changed: readonly string[], packages: readonly Package[]): string[] {
  const found = new Set<string>();
  for (const path of changed) {
    let best: Package | undefined;
    for (const pkg of packages) {
      const prefix = pkg.dir.endsWith("/") ? pkg.dir : `${pkg.dir}/`;
      if (path.startsWith(prefix) && (!best || pkg.dir.length > best.dir.length)) {
        best = pkg;
      }
    }
    if (best) {
      found.add(best.name);
    }
  }
  return [...found].sort();
}

/**
 * The runtime C a change edited that the gate's format step checks: the files
 * at `runtime/c`'s top level and in its `tests/`. A vendored tree below it
 * (`quickjs/`, `zmij/`) is upstream's and outside the check.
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

/** A phase's environment: the run's own, with the phase's owned values. */
function phaseEnvironment(env: NodeJS.ProcessEnv = {}): NodeJS.ProcessEnv {
  const child={...launchEnvironment};assignOwnedValues(child,env);
  return child;
}

async function run(phases: PhaseSequence, command: string, args: readonly string[], env: NodeJS.ProcessEnv = {}): Promise<number> {
  const invocation=command==='cargo'?[process.execPath,CARGO_OWNER,...args]:[command,...args];
  return statusOf(await phases.run(invocation[0]!, invocation.slice(1), { cwd: ROOT, env:phaseEnvironment(env) }));
}

function text(command: string, args: readonly string[], environment?:NodeJS.ProcessEnv): string {
  if(command==='cargo'&&!environment)throw Error('Cargo metadata requires the sealed inner environment');
  const invocation=command==='cargo'?[process.execPath,CARGO_OWNER,...args]:[command,...args];
  const result = spawnSync(invocation[0]!, invocation.slice(1), { cwd: ROOT, encoding: "utf8",...(environment?{env:environment}:{}) });
  if (result.status !== 0) {
    throw new Error(`${command} ${args.join(" ")}: ${result.stderr.trim()}`);
  }
  return result.stdout;
}

const ADMIT = fileURLToPath(new URL("./admit.ts", import.meta.url));
const TEST_OWNER = fileURLToPath(new URL("./test-profile.ts", import.meta.url));
const CLIPPY_OWNER = fileURLToPath(new URL("./clippy.ts", import.meta.url));

/** A heavy phase: its key in the tree's history, what it is, its scope's MemoryMax, and the workers it runs. */
type Phase = { key: string; what: string; memoryMax: string; workers: number };

/** The workers a cargo phase runs: the gate's slots on this machine. */
const CARGO_WORKERS = defaultSlots(hostObservations().availableWidth());

/**
 * A heavy command: admitted by the memory ledger for what this phase held
 * before in this tree, never more than its scope's MemoryMax or what the
 * machine could hold; niced, off CPUs 4-5, in the scope admit.ts gives it,
 * capped at that MemoryMax and at an agent's CPU rank.
 */
async function heavy(phases: PhaseSequence, phase: Phase, command: string, args: readonly string[], env: NodeJS.ProcessEnv = {}): Promise<number> {
  const most = Math.min(parseBytes(phase.memoryMax), machineMemory().totalBytes - SYSTEM_FLOOR_BYTES);
  const invocation=command==="cargo"?[process.execPath,CARGO_OWNER,...args]:[command,...args];
  const bounded = ["nice", "-n", "19", "taskset", "-c", cpusOffMeasurement(), ...invocation];
  const receipt=join(launchEnvironment.TMPDIR!,'inner-'+randomUUID()+'.json'),attempt=randomUUID();
  const child={...env,NTS_GATE_STEP:phase.key,NTS_GATE_STEP_ATTEMPT:attempt,NTS_GATE_STEP_RESULT:receipt};
  const status=await run(phases, process.execPath, [ADMIT, "--key", phase.key, "--workers", String(phase.workers), "--at-most", String(most),
    "--memory-max", phase.memoryMax, "--what", `inner loop: ${phase.what}`, "--", ...bounded], child);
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

function packages(): Package[] {
  const metadata = JSON.parse(text("cargo", ["metadata", "--no-deps", "--format-version", "1"],launchEnvironment));
  assertTestLayout(ROOT,metadata.packages);
  return metadata.packages.map((pkg: { name: string; manifest_path: string }) => ({
    name: pkg.name,
    dir: pkg.manifest_path.slice(ROOT.length + 1).replace(/\/Cargo\.toml$/, ""),
  }));
}

type Step = { name: string; status: number; seconds: number; stopped?: boolean };

const USAGE = `node tooling/gate/inner.ts [--base <rev>] [--no-agree] [--keep-going]

The gate's core commands, fast, before a change is queued: fmt, clippy, the
tests over the touched crates and the three backends in the nts-dev profile,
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
  const crates = [...new Set([...cratesTouched(changed, packages()), ...BACKENDS])].sort();
  console.log(`inner loop over ${base}..HEAD: ${changed.length} path(s), crates ${crates.join(" ")}`);

  const tests = [TEST_OWNER, "inner", ...crates.flatMap((name) => ["-p", name])];
  const runtimeC = formattedRuntimeC(changed).filter((path) => existsSync(join(ROOT, path)));
  const nativeFrontend = changed.some((path) => /^(compiler\/frontend-ts(?:rs)?|compiler\/semantic-schema|third_party\/tsrs)\//.test(path) || /^(Cargo\.(toml|lock)|rust-toolchain\.toml)$/.test(path));
  const after = join(ROOT, "target/nts-dev/nts");
  const host = /^host: (.+)$/m.exec(text("rustc", ["-vV"]))?.[1];
  if (!host) throw new Error("rustc names no host triple for the test runner");
  const runnerVar = `CARGO_TARGET_${host.toUpperCase().replace(/[-.]/g, "_")}_RUNNER`;
  if (launchEnvironment[runnerVar]) throw new Error(`${runnerVar} is already set`);
  const runner = join(launchEnvironment.TMPDIR!, "rust-test-runner.sh");
  const quote = (value:string) => "'" + value.replaceAll("'", "'\"'\"'") + "'";
  writeFileSync(runner, `#!/bin/sh\nexec ${quote(process.execPath)} ${quote(join(ROOT,"tooling/gate/rust-test-runner.ts"))} "$@"\n`);
  chmodSync(runner, 0o755);

  const phases = new PhaseSequence("inner loop");
  try {
    // main's pinned compiler, once, for every agree run: pin.ts can build it,
    // in the run's own environment, as every phase runs.
    let before: string | undefined;
    const pinned = async (): Promise<string | undefined> => {
      if (before !== undefined) return before;
      const result = await phases.run("node", ["tooling/conformance/pin.ts", base], { cwd: ROOT, env: phaseEnvironment(), capture: true });
      if (result.stopped) return undefined;
      if (result.status !== 0) throw new Error(`node tooling/conformance/pin.ts ${base}: ${(result.error ? String(result.error) : result.stderr).trim()}`);
      return before = result.stdout.trim().split("\n").at(-1) ?? "";
    };
    const agreeRun = (backend: string, rc: string) => async () => {
      const compiler = await pinned();
      if (compiler === undefined) return 1;
      return heavy(phases, { key: "inner-agree", what: "agree", memoryMax: "12G", workers: 4 }, "node", [relative(ROOT,fileURLToPath(new URL('../differential/agree.mjs',import.meta.url))), compiler, after, `--base=${base}`], {
        NTS_BACKEND: backend,
        NTS_RC: rc,
        NTS_AGREE_JOBS: "4",
        NTS_CHECKERS: "1",
      });
    };
    const agreeRuns: [string, string][] = [["c", "0"], ["llvm", "0"], ["jvm", "0"]];
    if (reachesCounting(changed)) agreeRuns.push(["c", "1"], ["llvm", "1"]);
    // `halts`: even --keep-going cannot authorize what follows a failed
    // build, which would test and agree against its stale binary.
    const plan: { name: string; halts?: boolean; body: () => Promise<number> }[] = [
      { name: "fmt", body: () => run(phases, "cargo", ["fmt", "--check"]) },
      ...(runtimeC.length === 0 ? [] : [{ name: "clang-format", body: () => run(phases, "clang-format", ["--style=file", "--dry-run", "-Werror", ...runtimeC]) }]),
      { name: "clippy", body: () => heavy(phases, { key: "inner-clippy", what: "clippy", memoryMax: "14G", workers: CARGO_WORKERS }, process.execPath, [CLIPPY_OWNER,"--cache"],{CARGO_TARGET_DIR:clippyTarget(launchEnvironment.CARGO_TARGET_DIR??join(ROOT,"target"))}) },
      { name: "build", halts: true, body: async () => {
        try { await capacity.admit(launchEnvironment.CARGO_TARGET_DIR??join(ROOT,'target'),'the inner loop compiler build',{signal:phases.signal}); }
        catch (error) { if (phases.stopped) return 1; throw error; }
        return heavy(phases, { key: "inner-build", what: "the compiler", memoryMax: "14G", workers: CARGO_WORKERS }, "cargo", ["build", "--profile", "nts-dev", "-p", "nts-cli"]);
      } },
      { name: "tests", body: () => heavy(phases, { key: "inner-tests", what: "the tests", memoryMax: "16G", workers: CARGO_WORKERS }, process.execPath, tests, { NTS_CHECKERS: "1", NTS_BIN: after, [runnerVar]: runner }) },
      // Native vendor integrity and complete reachable graphs over the corpus.
      ...(!nativeFrontend ? [] : [{ name: "frontend-tsrs", body: () => heavy(phases, { key: "inner-frontend-tsrs", what: "native frontend checks", memoryMax: "16G", workers: 4 },
        "sh", ["tooling/gate/all.sh", "--call", "frontend-tsrs"], { NTS_CHECKERS: "1" }) }]),
      ...(!agree ? [] : agreeRuns.map(([backend, rc]) => ({ name: `agree ${backend}${rc === "1" ? " rc" : ""}`, body: agreeRun(backend, rc) }))),
    ];

    const steps: Step[] = [];
    const notStarted: string[] = [];
    let halted = false;
    for (const { name, halts, body } of plan) {
      if (phases.stopped) { notStarted.push(name); continue; }
      if (halted) break;
      const began = Date.now();
      console.log(`\n== ${name}`);
      const status = await body();
      steps.push({ name, status, seconds: Math.round((Date.now() - began) / 1000), ...(phases.stopped ? { stopped: true } : {}) });
      // --keep-going goes past a red phase, never past a stop or a failed build.
      if (status !== 0 && (!keepGoing || halts)) halted = true;
    }

    console.log("\ninner loop summary");
    for (const { name, status, seconds, stopped } of steps) {
      console.log(`  ${stopped ? "STOPPED" : status === 0 ? "PASS" : "FAIL"}  ${name.padEnd(12)} ${String(seconds).padStart(5)}s`);
    }
    if (phases.stopped) {
      console.log(`stopped by ${phases.stopped}${notStarted.length ? `; not started: ${notStarted.join(", ")}` : ""}`);
      return 1;
    }
    const red = steps.some((it) => it.status !== 0);
    console.log(red ? "red: fix it before queueing" : "green: queue it with node tooling/landing/check.ts <commit>");
    return red ? 1 : 0;
  } finally { phases.end(); }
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
