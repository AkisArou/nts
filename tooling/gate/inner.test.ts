import {fixedMembersUnitCommand} from './test-cgroup-members.ts';
import {gitArguments} from "./git-arguments/main.ts";
import {fixtureEnvironment} from "./test-environment.ts";
// The inner loop's decisions: which Rust tests it runs (the landing's
// selection, every target when that fails), when reference counting is owed,
// which runtime C is formatted, and which CPUs heavy work may use.
//
//   node --test tooling/gate/inner.test.ts
//
// **The paths below name nothing in this repository on purpose.** The gate
// reads every file a step runs for the paths it names (`owed.mjs`,
// `stepInputs`), and this file is one of the `tooling` step's: a real
// directory written here, `compiler/codegen/c` say, made every change to that
// crate owe the `tooling` step.
import { test, type TestContext } from "node:test";
import { createInterface } from "node:readline";
import assert from "node:assert/strict";
import { cpusOffMeasurement, formattedRuntimeC, reachesCounting, readSelection, unitKillSignal, unitStopRequested } from "./inner.ts";
import { spawnSync } from "node:child_process";
import { randomUUID } from "node:crypto";
import { copyFileSync, existsSync, mkdirSync, readFileSync, rmSync, symlinkSync, utimesSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { isDeepStrictEqual } from "node:util";
import { copyModuleClosure } from "./module-closure-fixture.ts";
import {gateEnvironment} from './canonical-environment.ts';
import {hostEnvironment} from './host-environment.ts';
import { ownMemory } from "./test-memory.ts";
import { lineView } from "./live-admission.ts";
import { spawnTestUnit, startTestUnit, testUserManager } from "./test-unit.ts";
import { hangDeadline, waitFor, type HangDeadline } from "./test-wait.ts";
import { newTestScratch } from "./test-scratch.ts";
import { removable } from "./run-temporary.ts";
import {fixtureCargoEvidence} from './cargo-artifact-fixture.ts';
import { stopToolingSlice, toolingSliceArgs } from "./tooling-slice.ts";
import { startFixtureSlice } from "./tooling-slice-fixture.ts";
import { UserBusUnreachableError } from "./user-manager.ts";
import { generatedJavaScript } from "./generated-javascript.ts";
import { readRustRuntimeManifest } from "./rust-runtime-declarations.ts";
import { inspectRustRepoInputs } from "./rust-repo-inputs.ts";
import { DEBT_PATH } from "./rust-runtime-path-debt.ts";

const TARGETS = ["compiler/sample-alpha/src/lib.rs", "tooling/sample-beta/tests/integration.rs"];
const AUDITED_TEST = "sample/tests/integration.rs";
const AUDITED_INPUT = "sample/data/input.txt";
const RUNTIME_MANIFEST = "tooling/gate/rust-runtime-inputs.json";

test("a selection answer is read strictly: only a written answer narrows or skips, anything else runs every target", () => {
  assert.deepEqual(readSelection(() => JSON.stringify({ base: "b", tip: "t", targets: TARGETS })), { targets: TARGETS });
  assert.deepEqual(readSelection(() => JSON.stringify({ targets: null })), { targets: null });
  assert.deepEqual(readSelection(() => JSON.stringify({ targets: "all" })), { targets: "all" });
  for (const [why, read] of [
    ["no answer file", () => { throw Object.assign(Error("ENOENT"), { code: "ENOENT" }); }],
    ["a truncated answer", () => "{\"targets\":[\"compiler"],
    ["an empty list", () => JSON.stringify({ targets: [] })],
    ["a blank line, which NTS_RUST_TARGETS would drop", () => JSON.stringify({ targets: ["\n"] })],
    ["two targets in one entry", () => JSON.stringify({ targets: [TARGETS.join("\n")] })],
    ["a missing field", () => JSON.stringify({ base: "b" })],
    ["a line that is no target root", () => JSON.stringify({ targets: ["../outside.rs"] })],
  ] as const) {
    const answer = readSelection(read);
    assert.equal(answer.targets, "all", why);
    assert.ok(answer.failure, why);
  }
});

test("reference counting is owed by the compiler and the runtimes, not by tests alone", () => {
  assert.equal(reachesCounting(["compiler/sample-alpha/src/y.rs"]), true);
  assert.equal(reachesCounting(["runtime/sample.c"]), true);
  assert.equal(reachesCounting(["tests/sample/expected", "tooling/sample-beta/x.ts"]), false);
});

test("heavy work runs everywhere but CPUs 4 and 5", () => {
  assert.equal(cpusOffMeasurement(8), "0,1,2,3,6,7");
  assert.equal(cpusOffMeasurement(4), "0,1,2,3");
});

test("runtime C is formatted at the top level and in tests/, never in a vendored tree", () => {
  assert.deepEqual(
    formattedRuntimeC([
      "runtime/c/sample.c",
      "runtime/c/tests/sample.c",
      "runtime/c/vendored/sample.c",
      "runtime/c/sample.h",
      "runtime/c/sample.md",
    ]),
    ["runtime/c/sample.c", "runtime/c/tests/sample.c", "runtime/c/sample.h"],
  );
});

test("a terminal with no user unit does not query systemd for stops", () => {
  assert.equal(unitKillSignal(undefined, () => assert.fail("queried without an owned unit")), undefined);
  assert.equal(unitStopRequested(undefined, () => assert.fail("queried without an owned unit")), false);
});

test("a different unit's stop and the inner unit's restart do not stop the inner loop", () => {
  const jobs = [
    [1, "build.scope", "stop", "running", "/job/1", "/unit/build"],
    [2, "inner.service", "restart", "waiting", "/job/2", "/unit/inner"],
  ];
  assert.equal(unitStopRequested("inner.service", () => ({
    status: 0, signal: null, stdout: JSON.stringify({ type: "a(usssoo)", data: [jobs] }), stderr: "", retried: false,
  })), false);
});

test("an unanswered stop query keeps its user-manager instrument", () => {
  const failure = new UserBusUnreachableError("tooling-setup", "ListJobs did not answer");
  assert.throws(() => unitStopRequested("inner.service", () => { throw failure; }), error => error === failure);
});

test("an unanswered KillSignal query keeps its user-manager instrument", () => {
  const failure = new UserBusUnreachableError("tooling-setup", "KillSignal did not answer");
  assert.throws(() => unitKillSignal("inner.service", () => { throw failure; }), error => error === failure);
});

test("the configured signal keeps its number even without a Node signal name", () => {
  assert.equal(unitKillSignal("inner.service", () => ({
    status: 0, signal: null, stdout: "40\n", stderr: "", retried: false,
  })), 40);
});

/** Written by the stand-in admission when it receives a stop signal: it has
 * handled its stop and keeps joining its command. */
const admissionReceipt = (calls: string) => calls + ".admission-stopped";

type InnerTree = { root: string; memory: string; tree: string; calls: string; script: string; unit: string; env: NodeJS.ProcessEnv; unitArgs: (args: readonly string[]) => string[]; cargoCalls: () => string[][] };

type InnerFixtureOptions = {
  initial?: string;
  fails?: boolean;
  build?: (paths: { calls: string; compiler: string; fresh: string }) => string;
  admit?: "stand-in" | "real";
  holdFmt?: boolean;
  holdInnerSignal?: boolean;
  killSignal?: "SIGINT";
  pin?: (calls: string) => string;
  /** The stand-in selection's body, after it has recorded its start; it
   * writes its answer to \`answer\`. By default it answers TARGETS. */
  selection?: (calls: string) => string;
  /** CARGO_TARGET_DIR for the run, relative to the tree; Cargo's default when absent. */
  targetDirectory?: string;
};

/**
 * A copy of the inner CLI in a repository of its own, its cargo a fake on
 * PATH that logs each call to `calls`. `build` replaces the fake build's
 * body; `admit: "real"` keeps the real admission runner, which admits against
 * this fixture's own memory reading, where the stand-in runs the command at once.
 * `holdFmt` holds the fake fmt until the test writes the FIFO `${calls}.fmt-go`, so a test can
 * change the reading (`memory`) between the run's own start and its first admission.
 * `holdInnerSignal` holds the CLI's handler for the unit's stop signal.
 */
function innerTree(t: TestContext, { initial = "stale", fails = false, build, admit = "stand-in", holdFmt = false, holdInnerSignal = false,
  killSignal, pin, selection, targetDirectory }: InnerFixtureOptions = {}): InnerTree {
  const root = newTestScratch("inner-compiler"), tree = join(root, "tree"), bin = join(root, "bin");
  const unit = `nts-test-inner-compiler-${randomUUID()}`, { slice } = startFixtureSlice();
  t.after(() => {
    testUserManager("systemctl", ["stop", unit], {env:fixtureEnvironment(t)});
    stopToolingSlice(slice);
    removable(root); rmSync(root, { recursive: true, force: true });
  });
  copyModuleClosure(["tooling/gate/inner.ts", ...(admit === "real" ? ["tooling/gate/admit.ts"] : [])], tree);
  // Package inputs are explicit; the copied module graph has no install.
  mkdirSync(join(root, "node_modules"));
  symlinkSync(dirname(createRequire(import.meta.url).resolve("typescript/package.json")), join(root, "node_modules/typescript"));
  copyFileSync(new URL("../differential/oracle-toolchain.json", import.meta.url), join(tree, "tooling/differential/oracle-toolchain.json"));
  const script = join(tree, "tooling/gate/inner.ts");
  // Route the CLI's run storage into this fixture; its control flow is exact.
  writeFileSync(script, readFileSync(script, "utf8").replace("homedir()", JSON.stringify(join(root, "home"))));
  if (holdInnerSignal) {
    const entry = join(tree, "tooling/differential/command-entry/main.ts");
    const source = readFileSync(entry, "utf8");
    const handler = "const onSignal=(signal:CommandSignal)=>{";
    assert.ok(source.includes(handler), "the copied command entry owns the signal handler");
    // Keep the OS stop and the child's handlers real. Withhold the work of
    // inner's handler through exit so no scheduler choice can reverse the order.
    writeFileSync(entry, source.replace(handler, handler + `
      if (signal === ${JSON.stringify(killSignal ?? "SIGTERM")} && process.argv[1] === ${JSON.stringify(script)}) return;
    `));
  }
  writeFileSync(join(tree, ".tool-versions"), `nodejs ${process.versions.node}\n`);
  const manifest=readFileSync(new URL("../../Cargo.toml",import.meta.url),"utf8");
  writeFileSync(join(tree,"Cargo.toml"),"[workspace]\n"+manifest.split(/(?=^\[)/m).find(part=>part.startsWith("[profile.nts-dev]")));
  const auditedTarget = { source: AUDITED_TEST, name: "integration", kind: ["test"] };
  mkdirSync(dirname(join(tree, AUDITED_TEST)), { recursive: true });
  writeFileSync(join(tree, AUDITED_TEST), "#[test]\nfn reads() {}\n");
  // The audit CLI's declared inputs were staged by copyModuleClosure.
  writeFileSync(join(tree, RUNTIME_MANIFEST), JSON.stringify({ version: 1, targets: [
    { target: auditedTarget, declarations: { imports: [], assets: [] } },
  ], readers: [] }));
  writeFileSync(join(tree, DEBT_PATH), JSON.stringify({ version: 1, sites: [] }));
  mkdirSync(bin);
  const compiler = join(tree, "target/nts-dev/nts"), calls = join(root, "cargo.jsonl");
  if (pin) writeFileSync(join(tree, "tooling/conformance/pin.ts"), pin(calls));
  mkdirSync(dirname(compiler), { recursive: true });
  const executable = (value: string) => `#!${process.execPath}\nconsole.log(${JSON.stringify(value)});\n`;
  writeFileSync(compiler, executable(initial), { mode: 0o755 });
  utimesSync(compiler, 1, 1);
  writeFileSync(join(tree, ".gitignore"), "target/\n");
  // The build writes where Cargo would: under CARGO_TARGET_DIR when the run sets it.
  const builtDirectory = `(process.env.CARGO_TARGET_DIR??${JSON.stringify(join(tree, "target"))})+'/nts-dev'`, built = `(${builtDirectory}+'/nts')`;
  const fresh = `mkdirSync(${builtDirectory},{recursive:true});if(!existsSync(${built})||!readFileSync(${built},'utf8').includes('fresh')) writeFileSync(${built},${JSON.stringify(executable("fresh"))},{mode:0o755});`;
  writeFileSync(join(bin, "cargo"), `#!${process.execPath}
import {appendFileSync,existsSync,mkdirSync,watch,writeFileSync,readFileSync} from 'node:fs';import {spawnSync} from 'node:child_process';import assert from 'node:assert/strict';
import {durableRecord} from '../tree/tooling/gate/durable-record.ts';
${fixtureCargoEvidence}
const testTarget=fixtureTarget('fixture','test');
const args=process.argv.slice(2);appendFileSync(${JSON.stringify(calls)}, JSON.stringify(args)+'\\n');
if(args[0]==='metadata') {
  assert.ok(process.env.NTS_GATE_RUN_DIR.startsWith(${JSON.stringify(join(root,'home/.cache/nts-inner')+'/')}),'metadata inherited the outer environment');
  assert.equal(JSON.parse(process.env.NTS_GATE_ENV_CONTEXT).temporary.path,process.env.TMPDIR);
  writeFileSync(${JSON.stringify(calls+'.metadata-environment')},'canonical inner environment');
  if(args.includes('--offline')) {
    const target={...${JSON.stringify(auditedTarget)},src_path:process.cwd()+'/'+${JSON.stringify(AUDITED_TEST)},test:true,doctest:false};
    const packages=[{id:fixturePackageId,name:'sample',manifest_path:process.cwd()+'/sample/Cargo.toml',targets:[target],dependencies:[]}];
    console.log(JSON.stringify({version:1,workspace_members:[fixturePackageId],packages,resolve:{nodes:[{id:fixturePackageId,deps:[]}]}}));
  }
  else if(args.includes('--no-deps'))console.log(JSON.stringify({packages:[]}));
  else fixtureMetadata([testTarget]);
}
if(args[0]==='fmt'&&${holdFmt}) {
  writeFileSync(${JSON.stringify(calls+'.fmt-started')},'');
  // Blocks until the test writes the FIFO: the release is that event.
  readFileSync(${JSON.stringify(calls+'.fmt-go')});
}
if(args[0]==='clippy') writeFileSync(${JSON.stringify(calls+'.clippy-target')},process.env.CARGO_TARGET_DIR);
if(args[0]==='build') {
${build ? build({ calls, compiler, fresh }) : `  if(${fails}) process.exit(23);\n  ${fresh}`}
}
`, { mode: 0o755 });
  // The gate's steps are not under test here: the stand-in records the
  // environment the tests step was called with, and the compiler it would
  // test, which must be the fresh build.
  writeFileSync(join(tree, "tooling/gate/all.sh"), `#!/bin/sh
[ "$1 $2" = "--call tests" ] || exit 64
exec node "$(dirname "$0")/tests-stand-in.ts"
`, { mode: 0o755 });
  writeFileSync(join(tree, "tooling/gate/tests-stand-in.ts"), `import {appendFileSync,readFileSync} from 'node:fs';
import {durableRecord} from './durable-record.ts';
const e=process.env;
appendFileSync(${JSON.stringify(calls)},JSON.stringify(["tests"])+"\\n");
durableRecord(${JSON.stringify(calls + ".tests")},{cwd:process.cwd(),NTS_RUST_TARGETS:e.NTS_RUST_TARGETS??null,NTS_BIN:e.NTS_BIN,NTS_CHECKERS:e.NTS_CHECKERS,
  context:e.NTS_GATE_ENV_CONTEXT?JSON.parse(e.NTS_GATE_ENV_CONTEXT).temporary.path===e.TMPDIR:false,oracle:Boolean(e.NTS_ORACLE_DEPENDENCIES),
  run:e.NTS_GATE_RUN_DIR??null,compiler:readFileSync(e.NTS_BIN!,"utf8").includes("fresh")});
`);
  writeFileSync(join(tree, "tooling/gate/inner-selection.ts"), `import {durableRecord} from './durable-record.ts';
const [base,answer]=process.argv.slice(2);
durableRecord(${JSON.stringify(calls + ".selection")},{base,pid:process.pid});
${selection ? selection(calls) : `durableRecord(answer,{base,tip:base,targets:${JSON.stringify(TARGETS)}});`}
`);
  // The real admission runner is not under test here. Its private stand-in
  // runs only fake cargo, while the real inner CLI builds its normal commands.
  if (holdFmt) { const made = spawnSync("mkfifo", [calls + ".fmt-go"], { env: fixtureEnvironment(t), encoding: "utf8" }); assert.equal(made.status, 0, made.stderr); }
  if (admit === "stand-in") writeFileSync(join(tree, "tooling/gate/admit.ts"), `import {spawn} from 'node:child_process';
import {once} from 'node:events';
import {durableRecord} from './durable-record.ts';
const args=process.argv.slice(2),command=args.slice(args.indexOf('--')+1);
if(args[1]==='inner-agree') {
  durableRecord(${JSON.stringify(calls + ".agree-")}+process.env.NTS_BACKEND, command);
  process.exit(0);
}
// The command shares our phase group and receives its stop directly. Join
// it before exiting, as real admission does, so phase cleanup cannot kill
// a command that is still handling the stop. The receipt says this
// admission has handled its stop; a stopped build waits for it (below).
for (const signal of ['SIGHUP', 'SIGINT', 'SIGTERM']) process.on(signal, received => durableRecord(${JSON.stringify(admissionReceipt(calls))}, received));
const child = spawn(command[0], command.slice(1), {stdio: 'inherit'});
const [status] = await once(child, 'close');
process.exitCode = status ?? 1;
`);
  for (const args of [["init", "-q", "-b", "main"], ["add", "."], ["-c", "user.name=inner-test", "-c", "user.email=inner@example.invalid", "commit", "-qm", "fixture"]]) {
    const ran = spawnSync("git", gitArguments(args), {env:fixtureEnvironment(t), cwd: tree, encoding: "utf8" }); assert.equal(ran.status, 0, ran.stderr);
  }
  const memory = ownMemory(join(root, "memory"));
  const env = gateEnvironment(hostEnvironment(process.env),
    { run: join(root, "run"), owned: { ...memory, NTS_TOOLING_SLICE: slice, PATH: bin + ":" + process.env.PATH,
      ...(targetDirectory ? { CARGO_TARGET_DIR: join(tree, targetDirectory) } : {}) }, standalone: true }).env;
  const setenv = Object.entries(env).filter((entry): entry is [string,string] => entry[1] !== undefined).map(([key,value]) => `--setenv=${key}=${value}`);
  const unitArgs = (args: readonly string[]) => [...toolingSliceArgs(env,"agent"), `--unit=${unit}`, "--collect", "--wait", "--pipe", "--quiet",
    `--property=TimeoutStopSec=${UNIT_STOP_TIMEOUT_MS}ms`, "--property=LimitCORE=0", "--property=CPUAffinity=0-3 6-31",
    ...(killSignal ? [`--property=KillSignal=${killSignal}`] : []),
    ...setenv, ...fixedMembersUnitCommand([process.execPath, script, ...args])];
  const cargoCalls = () => existsSync(calls) ? readFileSync(calls, "utf8").trim().split("\n").map(line => JSON.parse(line) as string[]) : [];
  return { root, memory: join(root, "memory"), tree, calls, script, unit, env, unitArgs, cargoCalls };
}

type TestsCall = { cwd: string; NTS_RUST_TARGETS: string | null; NTS_BIN: string; NTS_CHECKERS: string; context: boolean; oracle: boolean; run: string | null; compiler: boolean };
const testsCall = (f: InnerTree): TestsCall => JSON.parse(readFileSync(f.calls + ".tests", "utf8")) as TestsCall;

test("inner audits working-tree Rust readers before starting selection or a build", t => {
  const f = innerTree(t);
  const run = () => spawnTestUnit(f.unitArgs(["--no-agree", "--keep-going"]), {env:fixtureEnvironment(t)});
  const source = join(f.tree, AUDITED_TEST);
  const input = join(f.tree, AUDITED_INPUT);
  mkdirSync(dirname(input), { recursive: true });
  writeFileSync(input, "untracked fixture input\n");
  const writeTest = (...expressions: string[]) => writeFileSync(source,
    `#[test]\nfn reads() {\n${expressions.map(expression => `    let _ = ${expression};\n`).join("")}}\n`);
  const assertRefused = (...diagnostics: RegExp[]) => {
    const result = run();
    assert.equal(result.status, 1, result.stdout + result.stderr);
    for (const diagnostic of diagnostics) assert.match(result.stderr, diagnostic);
    assert.match(result.stdout, /FAIL\s+rust-runtime-structure/);
    assert.equal(existsSync(f.calls + ".selection"), false);
    assert.ok(f.cargoCalls().every(args => args[0] === "metadata"), JSON.stringify(f.cargoCalls()));
  };

  writeTest('std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data/input.txt")',
    'std::fs::read_to_string("data/input.txt")');
  assertRefused(/sample\/tests\/integration\.rs:3: use repo_input for manifest-directory/,
    /sample\/tests\/integration\.rs:4: use repo_input for repository-path: .* -> sample\/data\/input\.txt/);
  writeTest(`repo_input::file("${AUDITED_INPUT}")`);
  assertRefused(/sample\/tests\/integration\.rs:3: undeclared Rust file input sample\/data\/input\.txt/);

  const path = join(f.tree, RUNTIME_MANIFEST);
  const manifest = readRustRuntimeManifest(path);
  manifest.targets[0]!.declarations.assets.push({ kind: "file", path: "../data/input.txt" });
  writeFileSync(path, JSON.stringify(manifest));
  const result = run();
  assert.equal(result.status, 0, result.stdout + result.stderr);
  assert.match(result.stdout, /PASS\s+rust-runtime-structure/);
  assert.equal(testsCall(f).compiler, true);
});

test("inner applies live main's ceiling and identifies debt that main retired after branching", t => {
  const f = innerTree(t);
  const env = fixtureEnvironment(t);
  const git = (...args: string[]) => {
    const result = spawnSync("git", gitArguments(args), { cwd: f.tree, env, encoding: "utf8" });
    assert.equal(result.status, 0, result.stderr);
    return result.stdout.trim();
  };
  const commit = (message: string) => git("-c", "user.name=inner-test", "-c", "user.email=inner@example.invalid", "commit", "-qam", message);
  const writeDebt = (...lines: string[]) => {
    const source = `#[test]\nfn reads() {\n${lines.join("\n")}\n}\n`;
    const {raw} = inspectRustRepoInputs(AUDITED_TEST, source);
    assert.equal(raw.length, lines.length);
    const sites = raw.map(({file,kind,expression}) => ({file,kind,expression,count:1}));
    writeFileSync(join(f.tree, AUDITED_TEST), source);
    writeFileSync(join(f.tree, DEBT_PATH), JSON.stringify({version:1,sites}));
  };
  const retired = '    let retired = env!("CARGO_MANIFEST_DIR");';
  const allowed = '    let allowed = option_env!("CARGO_MANIFEST_DIR");';
  const added = '    let added = env!("CARGO_MANIFEST_DIR");';
  writeDebt(retired, allowed);
  commit("legacy debt at branch point");
  const branchPoint = git("rev-parse", "HEAD");
  git("branch", "worker");
  git("update-ref", "refs/remotes/origin/main", branchPoint);
  writeDebt(allowed);
  commit("main retires one legacy site");
  git("switch", "worker");

  writeDebt(retired, allowed, added);
  const run = () => spawnTestUnit(f.unitArgs(["--no-agree", "--base", branchPoint]), {env});
  const red = run();
  assert.equal(red.status, 1, red.stdout + red.stderr);
  const lines = red.stderr.split("\n");
  const mainRetired = "main retired this site after your branch point: migrate it (rebase onto main to see main's form)";
  const retiredLine = lines.find(line => line.includes(`${AUDITED_TEST}:3: use repo_input`));
  assert.ok(retiredLine?.includes(mainRetired), red.stderr);
  const addedLine = lines.find(line => line.includes(`${AUDITED_TEST}:5: use repo_input`));
  assert.ok(addedLine && !addedLine.includes(mainRetired), red.stderr);
  assert.ok(!red.stderr.includes(`${AUDITED_TEST}:4:`), red.stderr);
  assert.equal(existsSync(f.calls + ".selection"), false);

  writeDebt(allowed);
  const green = run();
  assert.equal(green.status, 0, green.stdout + green.stderr);
  assert.match(green.stdout, /PASS\s+rust-runtime-structure/);
  assert.equal(testsCall(f).compiler, true);
});

for (const [initial, fails, keepGoing] of [["stale", false, false], ["fresh", false, false], ["stale", true, false], ["stale", true, true]] as const) {
  test(`--no-agree builds before tests: ${initial}, build fails=${fails}, keep-going=${keepGoing}`, t => {
    const f = innerTree(t, { initial, fails });
    const ran = spawnTestUnit(f.unitArgs(["--no-agree", ...(keepGoing ? ["--keep-going"] : [])]), {env:fixtureEnvironment(t)});
    assert.equal(ran.status, fails ? 1 : 0, ran.stdout + ran.stderr);
    assert.ok(existsSync(f.calls), ran.stdout + ran.stderr);
    const phases = f.cargoCalls();
    assert.equal(readFileSync(f.calls+".clippy-target","utf8"),join(f.tree,"target/clippy"));
    const build = phases.findIndex(args => args[0] === "build"), tests = phases.findIndex(args => args[0] === "tests");
    assert.ok(build >= 0, ran.stdout + ran.stderr);
    assert.deepEqual(phases[build], ["build", "--profile", "nts-dev", "-p", "nts-cli"]);
    if (fails) assert.equal(tests, -1, "a failed build must never test its stale compiler, even with --keep-going");
    else {
      assert.ok(tests > build, "both stale and fresh controls test only after a successful compiler build");
      const called = testsCall(f);
      assert.equal(called.compiler, true, "the tests step tests the fresh build");
      assert.equal(called.context, true, "the tests step runs in the run's canonical environment");
      assert.ok(called.run?.startsWith(join(f.root, "home/.cache/nts-inner") + "/"), JSON.stringify(called));
    }
  });
}

/** Within this bound of its stop a stopped run has exited: inner's drain of
 * its running phase, its summary, its run temporary's close and its exit.
 * Unloaded that takes about 0.1 s. Every fixture's phase drains at its
 * signal, so a stop that needed PHASE_STOP_GRACE_MS (45 s) to kill a phase is
 * itself a failure here: this bound is deliberately below that grace. The
 * fixture unit runs at this test's own priority (test-unit.ts's
 * testUnitPriority): at Nice=19 inside a landing's tooling run, where nice is
 * its only CPU share, its stop path alone outgrew this bound (#1522). Its
 * build keeps the `nice -n 19` inner gives every heavy phase. */
const STOPPED_WITHIN_MS = 20_000;
/** The fixture unit's TimeoutStopSec, derived so systemd's kill only backs
 * up STOPPED_WITHIN_MS: a run that ignores its stop fails by the deadline
 * assertion's message, never by systemd's bare status 1 first. A 5 s value
 * here killed a run that had drained and was exiting under a loaded landing
 * (#1331), before the test's own bound could decide. */
const UNIT_STOP_TIMEOUT_MS = STOPPED_WITHIN_MS + 5_000;

/** Sends the stop the way `how` says: to inner.ts alone (`systemctl kill
 * --kill-whom=main`, so nothing else of the unit hears it), or as the unit's stop. */
function stopUnit(t: TestContext, unit: string, how: "main" | "unit"): HangDeadline {
  const args = how === "main" ? ["kill", "--kill-whom=main", "--signal=SIGTERM", unit] : ["stop", "--no-block", unit];
  const sent = testUserManager("systemctl", args, {env:fixtureEnvironment(t), once: how === "main"});
  assert.equal(sent.status, 0, sent.stderr);
  return hangDeadline(STOPPED_WITHIN_MS);
}

const ONCE = [["SIGTERM"]] as const;
// Standard signals are not queued: a SIGTERM still pending when a second
// arrives is one delivery. A unit stop sends systemd's SIGTERM to every
// process of the unit, and inner's handler forwards one more to the phase
// group, so the build receives one or two: whether the two coalesce is the
// kernel's and the scheduler's choice, not inner's. Never three, never
// another signal.
const ONCE_OR_FORWARDED = [["SIGTERM"], ["SIGTERM", "SIGTERM"]] as const;
for (const { how, admit, holdInnerSignal, signal, status, received } of [
  // inner's forward alone: systemd signals only the main process.
  { how: "main", admit: "stand-in", holdInnerSignal: false, signal: "SIGTERM", status: 143, received: ONCE },
  { how: "unit", admit: "stand-in", holdInnerSignal: false, signal: "SIGTERM", status: 143, received: ONCE_OR_FORWARDED },
  // systemd's alone: inner's handler is held.
  { how: "unit", admit: "stand-in", holdInnerSignal: true, signal: "SIGTERM", status: 143, received: ONCE },
  // A real admission's scope is outside the unit: its build hears only the
  // admission's SIGTERM (observed in #1331's 20-run proof).
  { how: "unit", admit: "real", holdInnerSignal: true, signal: "SIGTERM", status: 143, received: ONCE },
  { how: "unit", admit: "real", holdInnerSignal: true, signal: "SIGINT", status: 130, received: ONCE },
] as const) {
  const description = holdInnerSignal
    ? `a unit ${signal} whose build finishes before inner's signal handler exits ${status} (${admit} admission)`
    : `a SIGTERM to ${how === "main" ? "inner.ts alone" : "its unit"} in the build phase, with --keep-going, starts no later phase, drains the build and exits 143`;
  test(description, async t => {
    // The build ends as cargo finishing its work would: exit 0 at its stop.
    // #1049's run tested that compiler after its stop. A message port keeps
    // the fake alive until then; nothing waits on time.
    // A real admission has its own scope with the default SIGTERM. The
    // enclosing service's KillSignal can differ from what the build receives.
    const buildSignal = admit === "real" ? "SIGTERM" : signal;
    // Under the stand-in the build finishes its drain only once the admission
    // has handled its own stop: the order in which #1320's landing found an
    // admission that ended at its stop, and the phase cleanup that followed
    // killed the build mid-record. The wait is the receipt's file event,
    // checked again once the watch is armed so an earlier receipt counts.
    const waitsForAdmission = admit === "stand-in";
    const f = innerTree(t, { admit, holdInnerSignal, killSignal: signal === "SIGINT" ? signal : undefined, build: ({ calls, fresh }) => `  ${fresh}
  const received = [];
  const drain = () => {
    durableRecord(${JSON.stringify(calls + ".build-drained")}, received);
    process.exit(0);
  };
  process.on(${JSON.stringify(buildSignal)}, signal => {
    received.push(signal);
    if (received.length > 1) return;
    ${waitsForAdmission ? `
    const receipt = ${JSON.stringify(admissionReceipt(calls))};
    watch(${JSON.stringify(dirname(calls))}, () => { if (existsSync(receipt)) drain(); });
    if (existsSync(receipt)) drain();` : "drain();"}
  });
  const {MessageChannel}=await import('node:worker_threads');new MessageChannel().port1.on('message',()=>{});
  durableRecord(${JSON.stringify(calls + ".build-started")}, process.pid);` });
    const { ended, stopped } = startTestUnit(f.unitArgs(["--no-agree", "--keep-going"]), {env:fixtureEnvironment(t)});
    await waitFor("the build to start", () => existsSync(f.calls + ".build-started"), { stopped });
    const deadline = stopUnit(t, f.unit, how);
    const result = await ended;
    const state = (path: string) => existsSync(path) ? readFileSync(path, "utf8").trim() : "absent";
    assert.ok(deadline.remaining() > 0, `not stopped within ${STOPPED_WITHIN_MS} ms of its stop; ` +
      (waitsForAdmission ? `the build waits for the admission's stop receipt (${state(admissionReceipt(f.calls))}); ` : "") +
      `drained: ${state(f.calls + ".build-drained")}\n` + result.stdout + result.stderr);
    assert.equal(result.status, status, result.stdout + result.stderr);
    const drained: unknown = JSON.parse(readFileSync(f.calls + ".build-drained", "utf8"));
    t.diagnostic(`the build received ${JSON.stringify(drained)}`);
    assert.ok(received.some(list => isDeepStrictEqual(list, drained)),
      `the build received the stop and drained: ${JSON.stringify(drained)} is none of ${JSON.stringify(received)}`);
    assert.equal(f.cargoCalls().some(args => args[0] === "tests"), false, "no phase started after the stop: " + result.stdout + result.stderr);
    assert.doesNotMatch(result.stdout, /^== tests/m, "the loop did not ask for tests after the stop");
    assert.match(result.stdout, /STOPPED\s+build/);
    assert.ok(result.stdout.includes(`stopped by ${signal}; not started: tests`), result.stdout);
    assert.throws(() => process.kill(JSON.parse(readFileSync(f.calls + ".build-started", "utf8")), 0), /ESRCH/, "nothing of the build outlives the run");
  });
}

for (const code of [0, 23]) {
  test(`an unstopped agree pin preserves captured output and exit handling (pin exits ${code})`, t => {
    const compiler = "/fixture pin/nts";
    const pinNote = "fixture pin progress";
    const diagnostic = "fixture pin diagnostic one\nfixture pin diagnostic two";
    const f = innerTree(t, { pin: () => generatedJavaScript(`
      process.stdout.write(${JSON.stringify(pinNote + "\n" + compiler + "\n")});
      process.stderr.write(${JSON.stringify(diagnostic + "\n")});
      process.exitCode = ${code};
    `) });
    const result = spawnTestUnit(f.unitArgs([]), {env:fixtureEnvironment(t)});
    assert.equal(result.status, code === 0 ? 0 : 1, result.stdout + result.stderr);
    assert.ok(!result.stdout.includes(pinNote) && !result.stdout.includes(compiler), result.stdout);
    assert.ok(!result.stdout.includes(diagnostic), result.stdout);
    if (code === 0) {
      assert.ok(!result.stderr.includes(diagnostic), result.stderr);
      for (const backend of ["c", "llvm", "jvm"]) {
        const command = JSON.parse(readFileSync(f.calls + ".agree-" + backend, "utf8"));
        assert.equal(command.at(-3), compiler);
      }
    } else {
      assert.match(result.stderr, /node tooling\/conformance\/pin\.ts [a-f0-9]+: fixture pin diagnostic one\nfixture pin diagnostic two/);
      assert.equal(existsSync(f.calls + ".agree-c"), false);
    }
  });
}

for (const exit of ["signal", "zero"] as const) {
  test(`a unit SIGTERM whose agree pin exits by ${exit} before inner's handler exits 143 without agreeing`, async t => {
    const f = innerTree(t, { holdInnerSignal: true, pin: calls => generatedJavaScript(`
      import {MessageChannel} from 'node:worker_threads';
      import {durableRecord} from '../gate/durable-record.ts';
      ${exit === "zero" ? `process.on('SIGTERM', () => {
        durableRecord(${JSON.stringify(calls + ".pin-drained")}, 'SIGTERM');
        console.log('/fixture pin/nts');
        process.exitCode = 0;
        port.close();
      });` : ""}
      const {port1: port} = new MessageChannel();
      port.on('message', () => {});
      durableRecord(${JSON.stringify(calls + ".pin-started")}, process.pid);
    `) });
    const { ended, stopped } = startTestUnit(f.unitArgs(["--keep-going"]), {env:fixtureEnvironment(t)});
    await waitFor("the agree pin to start", () => existsSync(f.calls + ".pin-started"), { stopped });
    const deadline = stopUnit(t, f.unit, "unit");
    const result = await ended;
    assert.ok(deadline.remaining() > 0, `not stopped within ${STOPPED_WITHIN_MS} ms of its stop`);
    assert.equal(result.status, 143, result.stdout + result.stderr);
    if (exit === "zero") assert.equal(JSON.parse(readFileSync(f.calls + ".pin-drained", "utf8")), "SIGTERM");
    assert.throws(() => process.kill(Number(readFileSync(f.calls + ".pin-started", "utf8")), 0), /ESRCH/, "nothing of the pin outlives the run");
    assert.equal(existsSync(f.calls + ".agree-c"), false, "no agree admission started");
    assert.doesNotMatch(result.stderr, /node tooling\/conformance\/pin\.ts /, "a stopped pin is not a pin failure");
    assert.match(result.stdout, /STOPPED\s+agree c/);
    assert.match(result.stdout, /stopped by SIGTERM; not started: agree llvm, agree jvm/);
  });
}

for (const how of ["main", "unit"] as const) {
  const description = `a SIGTERM to ${how === "main" ? "inner.ts alone" : "its unit"} while an admission waits, with --keep-going, withdraws it, releases nothing and starts nothing`;
  test(description, async t => {
    const f = innerTree(t, { admit: "real", holdFmt: true });
    const { child, ended, stopped } = startTestUnit(f.unitArgs(["--no-agree", "--keep-going"]), {env:fixtureEnvironment(t)});
    // The run's own oracle seal starts first; then, with 2 GiB available,
    // below the line's 4 GiB start floor, clippy's admission waits.
    await waitFor("fmt to start", () => existsSync(f.calls + ".fmt-started"), { stopped });
    ownMemory(f.memory, { availableKiB: 2 * 2 ** 20, totalKiB: 64_000_000 });
    writeFileSync(f.calls + ".fmt-go", "");
    const waiting = await new Promise<boolean>(resolve => {
      const seen = (line: string) => { if (/^memory: inner loop: clippy waits /.test(line)) resolve(true); };
      createInterface({ input: child.stdout }).on("line", seen);
      createInterface({ input: child.stderr }).on("line", seen);
      child.on("close", () => resolve(false));
    });
    if (!waiting) { const result = await ended; assert.fail("clippy's admission waits for memory its reading does not show: " + result.stdout + result.stderr); }
    const line = f.env.NTS_MEMORY_LEDGER!;
    // The selection starts with the loop: it has run already, or waits beside clippy.
    const waits = lineView(line).waiting.map(entry => entry.what);
    assert.ok(waits.includes("inner loop: clippy") && waits.every(what => ["inner loop: clippy", "inner loop: the Rust test selection"].includes(what)), JSON.stringify(waits));
    const deadline: HangDeadline = stopUnit(t, f.unit, how);
    const result = await ended;
    assert.ok(deadline.remaining() > 0, `not stopped within ${STOPPED_WITHIN_MS} ms of its stop`);
    assert.equal(result.status, 143, result.stdout + result.stderr);
    assert.deepEqual(lineView(line),{waiting:[],started:[]},
      "the wait was withdrawn, and nothing was admitted or left held\n" + result.stdout + result.stderr);
    assert.deepEqual(f.cargoCalls().filter(args => args[0] !== "metadata" && args[0] !== "fmt"), [], "neither clippy nor any later phase ran");
    assert.doesNotMatch(result.stdout, /^== build/m, "no later phase was asked for");
    assert.match(result.stdout, /stopped by SIGTERM; not started: build, tests/);
  });
}

test("the tests step runs the landing's selected targets with one checker per process, the sealed oracle and the fresh compiler from the run's own Cargo target", t => {
  // The default target holds a stale compiler; the run builds into target-alt.
  const f = innerTree(t, { targetDirectory: "target-alt" });
  const ran = spawnTestUnit(f.unitArgs(["--no-agree"]), {env:fixtureEnvironment(t)});
  assert.equal(ran.status, 0, ran.stdout + ran.stderr);
  const called = testsCall(f);
  assert.deepEqual(called.NTS_RUST_TARGETS?.split("\n"), TARGETS, "exactly the selection's targets, as the landing passes them");
  assert.deepEqual([called.NTS_CHECKERS, called.oracle, called.compiler, called.cwd], ["1", true, true, f.tree]);
  assert.equal(called.NTS_BIN, join(f.tree, "target-alt/nts-dev/nts"), "the compiler the build made, where Cargo put it");
  assert.equal(readFileSync(join(f.tree, "target/nts-dev/nts"), "utf8").includes("fresh"), false, "the default target's compiler stayed stale");
  const asked = JSON.parse(readFileSync(f.calls + ".selection", "utf8")) as { base: string };
  const main = spawnSync("git", gitArguments(["rev-parse", "main"]), { cwd: f.tree, encoding: "utf8", env: fixtureEnvironment(t) });
  assert.equal(asked.base, main.stdout.trim(), "the selection is asked of the loop's base");
  assert.match(ran.stdout, /Rust test targets: 2, the landing's: compiler\/sample-alpha\/src\/lib\.rs tooling\/sample-beta\/tests\/integration\.rs/);
});

test("a change the selection owes no tests runs none, as at its landing", t => {
  const f = innerTree(t, { selection: () => `durableRecord(answer,{base,tip:base,targets:null});` });
  const ran = spawnTestUnit(f.unitArgs(["--no-agree"]), {env:fixtureEnvironment(t)});
  assert.equal(ran.status, 0, ran.stdout + ran.stderr);
  assert.equal(existsSync(f.calls + ".tests"), false, "no tests step ran");
  assert.match(ran.stdout, /the landing's selection owes no Rust tests for this change/);
  assert.match(ran.stdout, /PASS\s+tests/);
});

// One failure end to end: readSelection's test covers each kind of bad answer.
for (const [why, body, reason] of [
  ["exits non-zero", `process.exit(3);`, /it exited 3/],
] as const) {
  test(`a selection that ${why} runs every Rust test target, never fewer`, t => {
    const f = innerTree(t, { selection: () => body });
    const ran = spawnTestUnit(f.unitArgs(["--no-agree"]), {env:fixtureEnvironment(t)});
    assert.equal(ran.status, 0, ran.stdout + ran.stderr);
    assert.equal(testsCall(f).NTS_RUST_TARGETS, null, "every target: NTS_RUST_TARGETS unset");
    assert.match(ran.stdout, /the Rust test selection failed \(/);
    assert.match(ran.stdout, reason);
    assert.match(ran.stdout, /Rust test targets: every one/);
  });
}

test("a loop red before its tests stops the selection it no longer needs, and only that", t => {
  // The build fails once the selection is running, so the loop has one to stop.
  const f = innerTree(t, { build: ({ calls }) => `  const held = ${JSON.stringify(calls + ".selection-held")};
  const fail = () => { if (existsSync(held)) process.exit(23); };
  watch(${JSON.stringify(dirname(calls))}, fail); fail();`, selection: calls => `
    import {MessageChannel} from 'node:worker_threads';
    const {port1: port} = new MessageChannel();
    port.on('message', () => {});
    process.on('SIGTERM', () => { durableRecord(${JSON.stringify(calls + ".selection-stopped")}, 'SIGTERM'); port.close(); process.exitCode = 143; });
    durableRecord(${JSON.stringify(calls + ".selection-held")}, process.pid);
  ` });
  const ran = spawnTestUnit(f.unitArgs(["--no-agree"]), {env:fixtureEnvironment(t)});
  assert.equal(ran.status, 1, ran.stdout + ran.stderr);
  assert.equal(JSON.parse(readFileSync(f.calls + ".selection-stopped", "utf8")), "SIGTERM", "the selection was stopped");
  assert.throws(() => process.kill(JSON.parse(readFileSync(f.calls + ".selection-held", "utf8")), 0), /ESRCH/, "nothing of the selection outlives the run");
  assert.match(ran.stdout, /FAIL\s+build/);
  assert.doesNotMatch(ran.stdout, /stopped by/, "the loop itself was not stopped");
  assert.equal(existsSync(f.calls + ".tests"), false);
});


test("a unit stop while the tests wait for the selection starts no tests admission, even before inner's handler runs", async t => {
  // The build is done and the tests phase waits on a selection still
  // running. The unit's stop drains the selection first; inner's handler is
  // held, so only the stop that phase's runChild reconciles can keep the
  // tests from starting.
  const f = innerTree(t, { holdInnerSignal: true, selection: calls => `
    import {MessageChannel} from 'node:worker_threads';
    const {port1: port} = new MessageChannel();
    port.on('message', () => {});
    process.on('SIGTERM', () => { durableRecord(${JSON.stringify(calls + ".selection-stopped")}, 'SIGTERM'); port.close(); process.exitCode = 143; });
    durableRecord(${JSON.stringify(calls + ".selection-held")}, process.pid);
  ` });
  const { child, ended, stopped } = startTestUnit(f.unitArgs(["--no-agree"]), {env:fixtureEnvironment(t)});
  const awaiting = new Promise<boolean>(resolve => {
    createInterface({ input: child.stdout }).on("line", line => { if (line === "== tests") resolve(true); });
    child.on("close", () => resolve(false));
  });
  if (!await awaiting) { const result = await ended; assert.fail("the tests phase never began: " + result.stdout + result.stderr); }
  await waitFor("the selection to be running", () => existsSync(f.calls + ".selection-held"), { stopped });
  const deadline = stopUnit(t, f.unit, "unit");
  const result = await ended;
  assert.ok(deadline.remaining() > 0, `not stopped within ${STOPPED_WITHIN_MS} ms of its stop`);
  assert.equal(result.status, 143, result.stdout + result.stderr);
  assert.equal(JSON.parse(readFileSync(f.calls + ".selection-stopped", "utf8")), "SIGTERM", "the selection drained at the stop");
  assert.equal(f.cargoCalls().some(args => args[0] === "tests"), false, "no tests admission started after the stop");
  assert.equal(existsSync(f.calls + ".tests"), false);
  assert.match(result.stdout, /STOPPED\s+tests/);
});
