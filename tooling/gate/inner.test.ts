import {fixedMembersUnitCommand} from './test-cgroup-members.ts';
import {gitArguments} from "./git-arguments/main.ts";
import {fixtureEnvironment} from "./test-environment.ts";
// The inner loop's decisions: which crates a change touches, when reference
// counting is owed, which runtime C is formatted, and which CPUs heavy work
// may use.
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
import { cpusOffMeasurement, cratesTouched, formattedRuntimeC, reachesCounting } from "./inner.ts";
import { spawnSync } from "node:child_process";
import { randomUUID } from "node:crypto";
import { copyFileSync, existsSync, mkdirSync, readFileSync, rmSync, symlinkSync, utimesSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { copyModuleClosure } from "./module-closure-fixture.ts";
import {gateEnvironment} from './canonical-environment.ts';
import {hostEnvironment} from './host-environment.ts';
import { ownMemory } from "./test-memory.ts";
import { lockLedger, readLedger } from "./memory-ledger.ts";
import { spawnTestUnit, startTestUnit, testUserManager } from "./test-unit.ts";
import { hangDeadline, waitFor, type HangDeadline } from "./test-wait.ts";
import { newTestScratch } from "./test-scratch.ts";
import { removable } from "./run-temporary.ts";
import { newToolingSlice, stopToolingSlice, toolingSliceArgs } from "./tooling-slice.ts";

const PACKAGES = [
  { name: "alpha", dir: "compiler/sample-alpha" },
  { name: "alpha-backend", dir: "compiler/sample-alpha/backend" },
  { name: "beta", dir: "tooling/sample-beta" },
];

test("a path belongs to the package whose directory is its longest prefix", () => {
  assert.deepEqual(
    cratesTouched(["compiler/sample-alpha/backend/src/x.rs", "compiler/sample-alpha/src/y.rs"], PACKAGES),
    ["alpha", "alpha-backend"],
  );
});

test("a directory name that only starts like a package's is not in it", () => {
  // `compiler/sample-alpha-extra` is not `compiler/sample-alpha`.
  assert.deepEqual(cratesTouched(["compiler/sample-alpha-extra/lib.rs"], PACKAGES), []);
});

test("a fixture, a doc or a script touches no crate", () => {
  assert.deepEqual(cratesTouched(["tests/sample/src/main.ts", "docs/sample.md"], PACKAGES), []);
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

type InnerTree = { root: string; memory: string; tree: string; calls: string; script: string; unit: string; env: NodeJS.ProcessEnv; unitArgs: (args: readonly string[]) => string[]; cargoCalls: () => string[][] };

/**
 * A copy of the inner CLI in a repository of its own, its cargo a fake on
 * PATH that logs each call to `calls`. `build` replaces the fake build's
 * body; `admit: "real"` keeps the real admission runner, which admits against
 * this fixture's own memory reading, where the stand-in runs the command at once.
 * `holdFmt` holds the fake fmt until the test writes the FIFO `${calls}.fmt-go`, so a test can
 * change the reading (`memory`) between the run's own start and its first admission.
 */
function innerTree(t: TestContext, { initial = "stale", fails = false, build, admit = "stand-in", holdFmt = false }:
  { initial?: string; fails?: boolean; build?: (paths: { calls: string; compiler: string; fresh: string }) => string; admit?: "stand-in" | "real"; holdFmt?: boolean } = {}): InnerTree {
  const root = newTestScratch("inner-compiler"), tree = join(root, "tree"), bin = join(root, "bin");
  const unit = `nts-test-inner-compiler-${randomUUID()}`, slice = newToolingSlice(true);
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
  writeFileSync(join(tree, ".tool-versions"), `nodejs ${process.versions.node}\n`);
  const manifest=readFileSync(new URL("../../Cargo.toml",import.meta.url),"utf8");
  writeFileSync(join(tree,"Cargo.toml"),"[workspace]\n"+manifest.split(/(?=^\[)/m).find(part=>part.startsWith("[profile.nts-dev]")));
  mkdirSync(bin);
  const compiler = join(tree, "target/nts-dev/nts"), calls = join(root, "cargo.jsonl");
  mkdirSync(dirname(compiler), { recursive: true });
  const executable = (value: string) => `#!${process.execPath}\nconsole.log(${JSON.stringify(value)});\n`;
  writeFileSync(compiler, executable(initial), { mode: 0o755 });
  utimesSync(compiler, 1, 1);
  writeFileSync(join(tree, ".gitignore"), "target/\n");
  const fresh = `if(!readFileSync(${JSON.stringify(compiler)},'utf8').includes('fresh')) writeFileSync(${JSON.stringify(compiler)},${JSON.stringify(executable("fresh"))},{mode:0o755});`;
  writeFileSync(join(bin, "cargo"), `#!${process.execPath}
import {appendFileSync,existsSync,writeFileSync,readFileSync} from 'node:fs';import {spawnSync} from 'node:child_process';import assert from 'node:assert/strict';
const args=process.argv.slice(2);appendFileSync(${JSON.stringify(calls)}, JSON.stringify(args)+'\\n');
if(args[0]==='metadata') {
  assert.ok(process.env.NTS_GATE_RUN_DIR.startsWith(${JSON.stringify(join(root,'home/.cache/nts-inner')+'/')}),'metadata inherited the outer environment');
  assert.equal(JSON.parse(process.env.NTS_GATE_ENV_CONTEXT).temporary.path,process.env.TMPDIR);
  writeFileSync(${JSON.stringify(calls+'.metadata-environment')},'canonical inner environment');
  console.log(JSON.stringify({packages:[]}));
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
if(args[0]==='test') {
  console.log(JSON.stringify({reason:'compiler-artifact',filenames:[${JSON.stringify(join(tree,'target/nts-dev/deps/fixture'))}],profile:{test:true,debuginfo:0}}));
  console.log(JSON.stringify({reason:'build-finished',success:true}));
  if(process.env.NTS_BIN!==${JSON.stringify(compiler)}||process.env.NTS_CHECKERS!=='1') process.exit(24);
  const ran=spawnSync(process.env.NTS_BIN,[],{encoding:'utf8'}); if(ran.status!==0||ran.stdout.trim()!=='fresh') process.exit(25);
}
`, { mode: 0o755 });
  // The real admission runner is not under test here. Its private stand-in
  // runs only fake cargo, while the real inner CLI builds its normal commands.
  if (holdFmt) { const made = spawnSync("mkfifo", [calls + ".fmt-go"], { env: fixtureEnvironment(t), encoding: "utf8" }); assert.equal(made.status, 0, made.stderr); }
  if (admit === "stand-in") writeFileSync(join(tree, "tooling/gate/admit.ts"), `import {spawnSync} from 'node:child_process';
const args=process.argv.slice(2),command=args.slice(args.indexOf('--')+1);
process.exit(spawnSync(command[0],command.slice(1),{stdio:'inherit'}).status??1);
`);
  for (const args of [["init", "-q", "-b", "main"], ["add", "."], ["-c", "user.name=inner-test", "-c", "user.email=inner@example.invalid", "commit", "-qm", "fixture"]]) {
    const ran = spawnSync("git", gitArguments(args), {env:fixtureEnvironment(t), cwd: tree, encoding: "utf8" }); assert.equal(ran.status, 0, ran.stderr);
  }
  const memory = ownMemory(join(root, "memory"));
  const env = gateEnvironment(hostEnvironment(process.env),
    { run: join(root, "run"), owned: { ...memory, NTS_TOOLING_SLICE: slice, PATH: bin + ":" + process.env.PATH }, standalone: true }).env;
  const setenv = Object.entries(env).filter((entry): entry is [string,string] => entry[1] !== undefined).map(([key,value]) => `--setenv=${key}=${value}`);
  // A run that ignores its stop is killed by its unit five seconds later, not ninety.
  const unitArgs = (args: readonly string[]) => [...toolingSliceArgs(env,"agent"), `--unit=${unit}`, "--collect", "--wait", "--pipe", "--quiet",
    "--property=RuntimeMaxSec=300s", "--property=TimeoutStopSec=5s", "--property=Nice=19", "--property=LimitCORE=0", "--property=CPUAffinity=0-3 6-31",
    ...setenv, ...fixedMembersUnitCommand([process.execPath, script, ...args])];
  const cargoCalls = () => existsSync(calls) ? readFileSync(calls, "utf8").trim().split("\n").map(line => JSON.parse(line) as string[]) : [];
  return { root, memory: join(root, "memory"), tree, calls, script, unit, env, unitArgs, cargoCalls };
}

for (const [initial, fails, keepGoing] of [["stale", false, false], ["fresh", false, false], ["stale", true, false], ["stale", true, true]] as const) {
  test(`--no-agree builds before tests: ${initial}, build fails=${fails}, keep-going=${keepGoing}`, t => {
    const f = innerTree(t, { initial, fails });
    const ran = spawnTestUnit(f.unitArgs(["--no-agree", ...(keepGoing ? ["--keep-going"] : [])]), {env:fixtureEnvironment(t)});
    assert.equal(ran.status, fails ? 1 : 0, ran.stdout + ran.stderr);
    assert.ok(existsSync(f.calls), ran.stdout + ran.stderr);
    assert.equal(readFileSync(f.calls+'.metadata-environment','utf8'),'canonical inner environment');
    const phases = f.cargoCalls();
    assert.equal(readFileSync(f.calls+".clippy-target","utf8"),join(f.tree,"target/clippy"));
    const build = phases.findIndex(args => args[0] === "build"), tests = phases.findIndex(args => args[0] === "test");
    assert.ok(build >= 0, ran.stdout + ran.stderr);
    assert.deepEqual(phases[build], ["build", "--profile", "nts-dev", "-p", "nts-cli"]);
    if (fails) assert.equal(tests, -1, "a failed build must never test its stale compiler, even with --keep-going");
    else assert.ok(tests > build, "both stale and fresh controls test only after a successful compiler build");
  });
}

/** Within this bound of its stop a stopped run has exited, far inside the
 * unit's own TimeoutStopSec (5 s here) plus the phase's 1 s drain. */
const STOPPED_WITHIN_MS = 20_000;

/** Sends the stop the way `how` says: to inner.ts alone (`systemctl kill
 * --kill-whom=main`, so nothing else of the unit hears it), or as the unit's stop. */
function stopUnit(t: TestContext, unit: string, how: "main" | "unit"): HangDeadline {
  const args = how === "main" ? ["kill", "--kill-whom=main", "--signal=SIGTERM", unit] : ["stop", "--no-block", unit];
  const sent = testUserManager("systemctl", args, {env:fixtureEnvironment(t), once: how === "main"});
  assert.equal(sent.status, 0, sent.stderr);
  return hangDeadline(STOPPED_WITHIN_MS);
}

for (const how of ["main", "unit"] as const) {
  test(`a SIGTERM to ${how === "main" ? "inner.ts alone" : "its unit"} in the build phase, with --keep-going, starts no later phase, drains the build and exits 143`, async t => {
    // The build ends as cargo finishing its work would: exit 0 at its stop.
    // #1049's run tested that compiler after its stop. A message port keeps
    // the fake alive until then; nothing waits on time.
    const f = innerTree(t, { build: ({ calls, fresh }) => `  ${fresh}
  process.on('SIGTERM',()=>{writeFileSync(${JSON.stringify(calls + ".build-drained")},'SIGTERM');process.exit(0);});
  const {MessageChannel}=await import('node:worker_threads');new MessageChannel().port1.on('message',()=>{});
  writeFileSync(${JSON.stringify(calls + ".build-started")},String(process.pid));` });
    const { ended, stopped } = startTestUnit(f.unitArgs(["--no-agree", "--keep-going"]), {env:fixtureEnvironment(t)});
    await waitFor("the build to start", () => existsSync(f.calls + ".build-started"), { stopped });
    const deadline = stopUnit(t, f.unit, how);
    const result = await ended;
    assert.ok(deadline.remaining() > 0, `not stopped within ${STOPPED_WITHIN_MS} ms of its stop`);
    assert.equal(result.status, 143, result.stdout + result.stderr);
    assert.equal(readFileSync(f.calls + ".build-drained", "utf8"), "SIGTERM", "the build received the stop and drained");
    assert.equal(f.cargoCalls().some(args => args[0] === "test"), false, "no phase started after the stop: " + result.stdout + result.stderr);
    assert.match(result.stdout, /STOPPED\s+build/);
    assert.match(result.stdout, /stopped by SIGTERM; not started: tests/);
    assert.throws(() => process.kill(Number(readFileSync(f.calls + ".build-started", "utf8")), 0), /ESRCH/, "nothing of the build outlives the run");
  });
}

for (const how of ["main", "unit", "withdrawal"] as const) {
  const description = how === "withdrawal"
    ? "a unit SIGTERM during an admission's withdrawal removes its waiter and starts nothing"
    : `a SIGTERM to ${how === "main" ? "inner.ts alone" : "its unit"} while an admission waits, with --keep-going, withdraws it, releases nothing and starts nothing`;
  test(description, async t => {
    const f = innerTree(t, { admit: "real", holdFmt: true });
    const lockReady = join(f.root, "withdrawal-lock-ready");
    if (how === "withdrawal") {
      writeFileSync(join(f.root, "bin", "flock"), `#!/bin/sh
if [ "$1" = -w ]; then printf ready > ${JSON.stringify(lockReady)}; fi
exec /usr/bin/flock "$@"
`, { mode: 0o755 });
    }
    const { child, ended, stopped } = startTestUnit(f.unitArgs(["--no-agree", "--keep-going"]), {env:fixtureEnvironment(t)});
    // The run's own oracle seal reserves first; then, with 2 GiB available,
    // all of it kept for the system, clippy's admission waits.
    await waitFor("fmt to start", () => existsSync(f.calls + ".fmt-started"), { stopped });
    ownMemory(f.memory, { availableKiB: 2 * 2 ** 20, totalKiB: 64_000_000 });
    writeFileSync(f.calls + ".fmt-go", "");
    const waiting = await new Promise<boolean>(resolve => {
      const seen = (line: string) => { if (/^memory: inner loop: clippy waits for /.test(line)) resolve(true); };
      createInterface({ input: child.stdout }).on("line", seen);
      createInterface({ input: child.stderr }).on("line", seen);
      child.on("close", () => resolve(false));
    });
    if (!waiting) { const result = await ended; assert.fail("clippy's admission waits for memory its reading does not show: " + result.stdout + result.stderr); }
    const ledger = f.env.NTS_MEMORY_LEDGER!;
    assert.deepEqual(readLedger(ledger).waiting.map(entry => entry.what), ["inner loop: clippy"]);
    let deadline: HangDeadline;
    if (how === "withdrawal") {
      // Hold the real lock until the whole unit has been signalled. The
      // first signal starts withdrawal, the second reaches its lock helper.
      let lock!: NonNullable<ReturnType<typeof lockLedger>>;
      await waitFor("the fixture to acquire the ledger lock", () => {
        const held = lockLedger(ledger);
        if (held === null) return false;
        lock = held;
        return true;
      }, { stopped });
      try {
        stopUnit(t, f.unit, "main");
        await waitFor("the withdrawal's contended lock", () => existsSync(lockReady), { stopped });
        const whole = testUserManager("systemctl", ["kill", "--kill-whom=all", "--signal=SIGTERM", f.unit], { env: fixtureEnvironment(t), once: true });
        assert.equal(whole.status, 0, whole.stderr);
        deadline = hangDeadline(STOPPED_WITHIN_MS);
      } finally { lock.release(); }
    } else deadline = stopUnit(t, f.unit, how);
    const result = await ended;
    assert.ok(deadline.remaining() > 0, `not stopped within ${STOPPED_WITHIN_MS} ms of its stop`);
    assert.equal(result.status, 143, result.stdout + result.stderr);
    assert.deepEqual(readLedger(ledger), { waiting: [], admitted: [] },
      "the wait was withdrawn, and nothing was admitted or left held\n" + result.stdout + result.stderr);
    assert.deepEqual(f.cargoCalls().filter(args => args[0] !== "metadata" && args[0] !== "fmt"), [], "neither clippy nor any later phase ran");
    assert.doesNotMatch(result.stdout, /^== build/m, "no later phase was asked for");
    assert.match(result.stdout, /stopped by SIGTERM; not started: build, tests/);
  });
}
