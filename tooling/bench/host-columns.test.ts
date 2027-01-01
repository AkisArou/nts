import {scriptedCommand,commandSample,commandObservationFixture} from '../gate/command-observations-fixture.ts';
import assert from "node:assert/strict";
import { test } from "node:test";
import { readFileSync } from "node:fs";
import { stripTypeScriptTypes } from "node:module";
import { parse } from "acorn";
import { typedTimer } from "./typed-timer.ts";
import { parseMeasurement, buildCommand, buildFailure, coldStartup, countedCell, countSettle, hostColumns, launchColumns, launchComparators, launchCpu, ntsIdentity, oracleRun, projectedTimer } from "./host-columns.ts";
import { comparatorWorkspace, workspacePath } from "./comparator-workspace.ts";
import { pinnedComparators } from "./comparator-pins.ts";
import { netCount } from "./count-driver.ts";
import { chmodSync, rmSync, utimesSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { execFileSync, spawnSync } from "node:child_process";
import { gitArguments } from "../gate/git-arguments/main.ts";
import { sourceDigest } from "./source-identity.ts";
import { buildLauncher, launchEnvironment } from "./launcher.ts";
import { LAUNCH_PROTOCOL } from "./launch-cell.ts";
import { dirname, join } from "node:path";
import { existsSync, mkdirSync, writeFileSync } from "node:fs";
import {activeCommand, COMPILE_CPU_BOUND_SECONDS} from "../gate/active-command.ts";
import {assertObservedGroupEmpty, type ProcessGroupBirth} from "../gate/process-group.ts";
import {processIdentity} from "../gate/live-admission.ts";
import {testScratch} from "../gate/test-scratch.ts";
import {TEST_HANG_MS} from "../gate/test-wait.ts";
function receipt() {
  return {
    command: ["probe"],
    cwd: "/",
    startedAt: "2026-10-29T00:00:00Z",
    finishedAt: "2026-10-29T00:00:01Z",
    status: 0 as number | null,
    signal: null as string | null,
    stdout: "123.5 4000000000000000\n",
    stderr: "",
    wallNanoseconds: 1e9,
    cpu5: null,
  };
}
test("typed timing projection erases to the one canonical loop", () => {
  const source = readFileSync(
    new URL("../../benchmarks/common/bench.mjs", import.meta.url),
    "utf8",
  );
  const projected = typedTimer(source);
  const syntax = (s: string) =>
    JSON.stringify(
      parse(stripTypeScriptTypes(s), { ecmaVersion: "latest", sourceType: "module" }),
      (key, value) =>
        key === "start" || key === "end"
          ? undefined
          : typeof value === "bigint"
            ? String(value) + "n"
            : value,
    );
  assert.equal(syntax(projected), syntax(source));
  assert.throws(
    () =>
      typedTimer(source.replace("export function measure(run)", "export function renamed(run)")),
    /canonical timer changed/,
  );
});
test("host observations distinguish checksum, CPU budget, abort and hang", () => {
  const r = receipt();
  assert.deepEqual(parseMeasurement(r, "4000000000000000"), {
    ns: 123.5,
    checksum: "4000000000000000",
  });
  for (const [changed, status] of [
    [{ stdout: "123.5 0000000000000000" }, "INVALID"],
    [{ signal: "SIGXCPU", status: null }, "OVER_BUDGET"],
    [{ status: 124 }, "TIMED_OUT"],
    [{ signal: "SIGSEGV", status: null }, "ABORTED"],
    [{ stdout: "" }, "INVALID"],
  ] as const) {
    const observed = parseMeasurement({ ...r, ...changed }, "4000000000000000");
    assert.ok("status" in observed);
    assert.equal(observed.status, status);
    assert.equal(observed.nanoseconds, null);
  }
});

test("a count's node oracle is one startup-protocol call, checked and never counted", async t => {
  const cwd = testScratch(t, "node-oracle");
  const body = `if (process.env.NTS_BENCH_STARTUP !== "1") process.exit(3); process.stdout.write("17 00000000000000ab\\n");`;
  const oracle = await oracleRun(process.execPath, ["-e", body], cwd);
  assert.equal(oracle.status, "OK");
  assert.equal(oracle.checksum, "00000000000000ab");
  assert.equal(oracle.nanoseconds, 17);
  assert.equal("instructions" in oracle, false, "the oracle is not a counted column");
  const failed = await oracleRun(process.execPath, ["-e", "process.exit(2)"], cwd);
  assert.equal(failed.status, "ABORTED");
  assert.equal(failed.checksum, null);
  // The oracle is untimed work: a measurement affinity the session inherits,
  // CPU 4 or any other, neither places it on the reserved pair nor aborts it.
  const inherited = process.env.NTS_BENCH_CPUS;
  t.after(() => { if (inherited === undefined) delete process.env.NTS_BENCH_CPUS; else process.env.NTS_BENCH_CPUS = inherited; });
  for (const cpus of ["4", "7"]) {
    process.env.NTS_BENCH_CPUS = cpus;
    const oracle = await oracleRun(process.execPath, ["-e", body], cwd);
    assert.equal(oracle.status, "OK", `NTS_BENCH_CPUS=${cpus}: ${oracle.reason}`);
    // Where the child ran is the taskset list its receipt names.
    const [receipt] = (oracle.details as { attempts: { command: string[] }[] }).attempts;
    const at = receipt!.command.indexOf("taskset");
    assert.equal(receipt!.command[at + 1], "-c");
    const placed = receipt!.command[at + 2]!.split(",").map(Number);
    assert.ok(placed.length > 0 && !placed.includes(4) && !placed.includes(5), `NTS_BENCH_CPUS=${cpus}: ran on ${placed}`);
  }
});
test("comparator builds share the compile bound and record a spinning child without blocking the next build", async t => {
  const root=testScratch(t,"comparator-build-bound");
  const supervise:typeof activeCommand=async(command,args,options)=>{
    assert.equal(options.eachProcessCpuSeconds,COMPILE_CPU_BOUND_SECONDS);
    return args.includes('--next')?scriptedCommand(command,options,[],{stdout:'next built'}):
      scriptedCommand(command,options,[commandSample(300,{cpu:60_000,own:0,busy:true,processOwn:{pid:71,cpu:60_000}})]);
  };
  const stopped=await buildCommand('/supplied-driver',[],root,{supervise});
  assert.match(stopped.timeout??"",/process \d+ own CPU reached/);
  const cell=buildFailure(stopped);
  assert.equal(cell.status,"TIMED_OUT");
  assert.match(cell.reason??"",/^timed out building:/);
  assert.equal(cell.nanoseconds,null);
  const next=await buildCommand('/supplied-driver',['--next'],root,{supervise});
  assert.equal(next.status,0,next.stderr);
  assert.equal(next.stdout,"next built");
});

test("an unmeasured comparator build keeps its hold instead of yielding a failure cell", async t => {
  const root=testScratch(t,"comparator-build-hold");
  const supervise:typeof activeCommand=async(command,_args,options)=>scriptedCommand(command,{...options,idleMs:200},[commandSample(200)]);
  await assert.rejects(()=>buildCommand("python3",["-c","import time; time.sleep(60)"],root,
    {supervise}),/build not measured:.*hung/);
});

test("inactivity becomes a timeout cell for the optional build", async t => {
  const cwd = testScratch(t, "optional-build-idle");
  const supervise: typeof activeCommand = async (command, _args, options) => {
    assert.equal(options.reportLiveness, false);
    return scriptedCommand(command, options, [commandSample(300)]);
  };
  const result = await buildCommand("/supplied-driver", [], cwd, {
    budget: { elapsedMs: 2000, idleMs: 300 },
    supervise,
  });
  assert.equal(buildFailure(result).status, "TIMED_OUT");
  assert.equal(buildFailure(result).reason, "timed out building: inactivity bound of 0.3 s reached");
  assert.match(result.supervision ?? "", /command NOT RUN \(hung\)/);
});

test("the optional build's elapsed bound drains a live checker and permits another build", async t => {
  const cwd = testScratch(t, "optional-build-elapsed");
  const deadline = new AbortController();
  const timer = t.mock.method(AbortSignal, "timeout", () => deadline.signal);
  const control = commandObservationFixture();
  let birth: ProcessGroupBirth | undefined;
  const supervise: typeof activeCommand = async (command, args, options) => {
    return activeCommand(command, args, {
      ...options,
      onActivity() { deadline.abort(); },
      observations: {
        ...control.observations,
        watch(watch) {
          const identity = processIdentity(watch.group);
          assert.ok(identity);
          assert.equal(identity.start, String(watch.started));
          birth = { version: 1, pid: watch.group, started: watch.started, boot: identity.boot };
          return control.observations.watch(watch);
        },
      },
    });
  };
  const checker = 'console.log("checker-ready"); process.stdin.resume();';
  const parent = `
    require("node:child_process").spawn(process.execPath, ["-e", ${JSON.stringify(checker)}],
      { stdio: ["pipe", "inherit", "inherit"] });
  `;
  const budget = { elapsedMs: 2000, idleMs: TEST_HANG_MS };
  const stopped = await buildCommand(process.execPath, ["-e", parent], cwd, { budget, supervise });
  assert.equal(timer.mock.callCount(), 1);
  assert.deepEqual(timer.mock.calls[0]?.arguments, [budget.elapsedMs]);
  timer.mock.restore();
  assert.match(stopped.stdout, /checker-ready/);
  assert.equal(buildFailure(stopped).status, "TIMED_OUT");
  assert.equal(buildFailure(stopped).reason, "timed out building: elapsed bound of 2 s reached");
  assertObservedGroupEmpty(birth);
  const next = await buildCommand(process.execPath, ["-e", 'console.log("next built")'], cwd, {
    budget: { elapsedMs: TEST_HANG_MS, idleMs: TEST_HANG_MS },
  });
  assert.equal(next.status, 0, next.stderr);
  assert.equal(next.stdout, "next built\n");
  assert.equal(next.timeout, undefined);
});

test("an optional build that keeps making progress past the idle window completes", async t => {
  const cwd = testScratch(t, "optional-build-progress");
  const budget = { elapsedMs: TEST_HANG_MS, idleMs: 300 };
  const control = commandObservationFixture();
  const release = join(cwd, "release");
  const child = `
    const watcher = require("node:fs").watch(".", () => {
      if (!require("node:fs").existsSync("release")) return;
      watcher.close();
      console.log("built");
    });
    console.log("ready");
  `;
  const supervise: typeof activeCommand = async (command, args, options) => {
    let ready = false;
    return activeCommand(command, args, {
      ...options,
      observations: control.observations,
      onActivity() {
        if (ready) return;
        ready = true;
        control.sample(200, { cpu: 1 });
        control.sample(400, { cpu: 2 });
        control.sample(600, { cpu: 3 });
        writeFileSync(release, "");
      },
    });
  };
  const result = await buildCommand(process.execPath, ["-e", child], cwd, { budget, supervise });
  assert.equal(result.status, 0, result.stderr);
  assert.equal(result.stdout, "ready\nbuilt\n");
  assert.equal(result.timeout, undefined);
});

test("the cold-startup arm is one launch of the launch timer, under its named protocol", async t => {
  const dir = testScratch(t, "cold-startup");
  const script = join(dir, "cold.sh");
  writeFileSync(script, '[ "$NTS_BENCH_STARTUP" = 1 ] || exit 7\necho "123.5 4000000000000000"\n');
  const cold = { launcher: buildLauncher(join(dir, "bin"), String(launchCpu().cpu)), directory: join(dir, "cold"), cwd: dir };
  const observed = await coldStartup(cold, "/bin/sh", [script], "4000000000000000", "case-node") as Record<string, unknown>;
  assert.equal(observed.protocol, LAUNCH_PROTOCOL);
  assert.equal(observed.status, "OK");
  assert.ok(typeof observed.wallNanoseconds === "number" && observed.wallNanoseconds > 0);
  assert.deepEqual(observed.argv, ["/bin/sh", script]);
  assert.equal((await coldStartup(cold, "/bin/sh", [script], "5000000000000000", "case-bun") as Record<string, unknown>).status, "INVALID");
  writeFileSync(script, "exit 1\n");
  assert.equal((await coldStartup(cold, "/bin/sh", [script], "4000000000000000", "case-aot") as Record<string, unknown>).status, "ABORTED");
});

test("launch rows refuse an nts that is missing or built from other sources than the measured commit's, whatever its mtime", t => {
  const dir = testScratch(t, "nts-identity"), root = fileURLToPath(new URL("../..", import.meta.url));
  const git = (...args: string[]) => execFileSync("git", gitArguments(args), { cwd: root, encoding: "utf8" }).trim();
  const head = git("rev-parse", "HEAD"), changed = git("log", "-1", "--format=%H", head, "--", "compiler");
  const nts = join(dir, "nts");
  assert.throws(() => ntsIdentity(nts, root, head), /does not exist/);
  const built = (source: string, depInfo: string | null = `${nts}: ${root}Cargo.lock ${root}compiler/core/src/lib.rs`) => {
    writeFileSync(nts, `#!/bin/sh\necho "nts 0.0.0"\n${source}\n`);
    chmodSync(nts, 0o755);
    utimesSync(nts, new Date(), new Date()); // a fresh copy, as the nightly's: the mtime decides nothing
    if (depInfo === null) rmSync(nts + ".d", { force: true });
    else writeFileSync(nts + ".d", depInfo + "\n");
  };
  built(`echo "source digest ${sourceDigest(root, `${changed}~1`, "nts")}"`);
  assert.throws(() => ntsIdentity(nts, root, head), /was not built from .*'s sources/);
  built("");
  assert.throws(() => ntsIdentity(nts, root, head), /names no source digest/);
  const digest = sourceDigest(root, head, "nts");
  built(`echo "source digest ${digest}"`, null);
  assert.throws(() => ntsIdentity(nts, root, head), /nts\.d is missing/);
  built(`echo "source digest ${digest}"`, `${nts}: ${root}Cargo.lock ${root}docs/README.md`);
  assert.throws(() => ntsIdentity(nts, root, head), /reads files outside its source roots .*docs\/README\.md/);
  built(`echo "source digest ${digest}"`);
  assert.equal(ntsIdentity(nts, root, head).sourceDigest, digest);
});

/** The count driver's own outcome for a JIT column whose every process prints
 * `checksum`: `floor` instructions in each empty window and `perOperation`
 * more per operation in each work window, or, given `work`, that fixed count
 * in every work window. */
async function counted(checksum: string, brackets: { floor: number; perOperation?: number; work?: number }) {
  const work = (n: number) => brackets.work ?? brackets.floor + n * brackets.perOperation!;
  return netCount(async (n, warmup, _arm, empties, works, primes) => ({
    value: { checksum, n, warmup, nsPerOp: n ? 2 : 0 },
    works: Array.from({ length: works }, () => work(n)),
    primes: Array.from({ length: primes }, () => work(n)),
    empties: Array.from({ length: empties }, () => brackets.floor),
  }), { kind: "jit", reference: null }).catch((error: unknown) => error instanceof Error ? error : new Error(String(error)));
}
test("a counted host cell is held to the oracle, and a load-failed count is informational, never a checksum", async () => {
  const ok = countedCell(await counted("4008000000000000", { floor: 1_000_000, perOperation: 1_000_000 }), "4008000000000000", null);
  assert.equal(ok.status, "OK");
  assert.equal(ok.instructions, 100_000_000);
  assert.equal(ok.counted_reps, 100);
  // #1109: strings under load, node's empty window above its one-operation probe.
  const loaded = await counted("4008000000000000", { floor: 1_284_187, work: 1_065_373 });
  assert.ok(loaded instanceof Error, "a negative calibration is no count");
  const failed = countedCell(loaded, "4008000000000000", null);
  assert.equal(failed.status, "INVALID");
  assert.match(failed.reason!, /^count failed: count driver: /);
  assert.equal(failed.instructions, undefined);
  assert.equal((failed.details as { calibration: string }).calibration, "failed");
  // A count whose checksum leaves the oracle's is a disagreement, not a count.
  assert.equal(countedCell(await counted("4014000000000000", { floor: 1_000_000, perOperation: 1_000_000 }), "4008000000000000", null).reason,
    "Checksum disagreement; no count accepted");
});
test("the node oracle is the uncounted first call of the same entry and input", async t => {
  const dir = testScratch(t, "node-oracle-first-call");
  const timer = join(dir, "timer.ts"), entry = join(dir, "entry.ts");
  writeFileSync(timer, projectedTimer(readFileSync(new URL("../../benchmarks/common/bench.mjs", import.meta.url), "utf8")));
  // Each call answers a larger number, so a warmed call is told from the first.
  writeFileSync(entry, `import { measure } from ${JSON.stringify(timer)};\nlet calls = 0;\nconst input = Number(process.argv[2]);\nmeasure(() => input + calls++);\n`);
  const bits = (value: number) => { const view = new DataView(new ArrayBuffer(8)); view.setFloat64(0, value); return view.getBigUint64(0).toString(16).padStart(16, "0"); };
  const three = await oracleRun(process.execPath, [entry, "3"], dir);
  assert.equal(three.status, "OK", three.reason ?? "");
  assert.equal(three.checksum, bits(3));
  // The counted brackets print the first call's checksum on the same input
  // (bench.mjs `measure`): a different size or a warmed call is a mismatch.
  const brackets = { floor: 1_000_000, perOperation: 1_000_000 };
  assert.equal(countedCell(await counted(bits(3), brackets), three.checksum!, null).status, "OK");
  for (const other of [bits(5), bits(4)])
    assert.equal(countedCell(await counted(other, brackets), three.checksum!, null).status, "INVALID");
  assert.equal((await oracleRun(process.execPath, [entry, "5"], dir)).checksum, bits(5));
  writeFileSync(entry, "process.exit(3);\n");
  const crashed = await oracleRun(process.execPath, [entry, "3"], dir);
  assert.equal(crashed.status, "ABORTED");
  assert.equal(crashed.checksum, null);
});

test("a count's settle configuration pairs the named store with the host its entry built, and is absent without a store", () => {
  const host = { cpuModel: () => "Test CPU @ 1.00GHz" };
  assert.equal(countSettle(host, {}), undefined);
  const commit = { commit: "a".repeat(40) }, counted_at = JSON.stringify(commit);
  assert.deepEqual(countSettle(host, { NTS_BENCH_COUNT_SETTLE_STORE: "/out/count-settle", NTS_BENCH_COUNT_COUNTED_AT: counted_at }),
    { store: "/out/count-settle", host, counted_at: commit });
  assert.throws(() => countSettle(host, { NTS_BENCH_COUNT_SETTLE_STORE: "out/count-settle", NTS_BENCH_COUNT_COUNTED_AT: counted_at }), /the settle store must be absolute/);
  assert.throws(() => countSettle(host, { NTS_BENCH_COUNT_SETTLE_STORE: "/out/count-settle" }), /names the commit it ran at in NTS_BENCH_COUNT_COUNTED_AT/);
  assert.throws(() => countSettle(host, { NTS_BENCH_COUNT_SETTLE_STORE: "/out/count-settle", NTS_BENCH_COUNT_COUNTED_AT: '{"commit":"HEAD"}' }), /counted_at commit is not a full commit SHA/);
});

test("host columns refuse a relative output directory, which a comparator's workspace cwd would resolve elsewhere", async () => {
  const root = fileURLToPath(new URL("../..", import.meta.url));
  await assert.rejects(hostColumns(root, "fib", "bench.mjs", [], "target/bench", [], undefined), /the output directory must be absolute/);
  await assert.rejects(launchColumns(root, "startup-hello", "target/bench", "nts", "HEAD", []), /the output directory must be absolute/);
});

test("a launch row's comparators run the staged entry from the workspace and read nothing planted beside the case", async t => {
  const pins = pinnedComparators(fileURLToPath(new URL("../..", import.meta.url)));
  if (!pins.bun) { t.skip("the pinned Bun is not installed"); return; }
  const dir = testScratch(t, "launch-comparators"), repository = join(dir, "repository"), marker = join(dir, "marker.log");
  const entry = join(repository, "benchmarks/cases/launch/case.ts");
  mkdirSync(dirname(entry), { recursive: true });
  writeFileSync(entry, 'const greeting: string = "hello, " + (process.env.FOO ?? "world");\nconsole.log(greeting);\n');
  // A stray root: a .env, and a Bun config whose preload marks every run that reads it.
  writeFileSync(join(repository, ".env"), "FOO=planted\n");
  writeFileSync(join(repository, "planted.ts"), `import { appendFileSync } from "node:fs";\nappendFileSync(${JSON.stringify(marker)}, "ran\\n");\n`);
  writeFileSync(join(repository, "bunfig.toml"), 'preload = ["./planted.ts"]\n');
  const environment = launchEnvironment(join(dir, "environment"));
  const run = (argv: string[], cwd: string) => spawnSync(argv[0]!, argv.slice(1), { cwd, env: environment, encoding: "utf8" });
  const workspace = comparatorWorkspace(repository, ["benchmarks/cases/launch/case.ts"], workspacePath(dir, "launch"));
  try {
    // ScriptC's build from the workspace is the workload rows' (tests/count.rs); here only the engines.
    const plan = await launchComparators(repository, { ...pins, scriptc: null }, workspace, workspace.staged(entry), join(dir, "build"));
    assert.deepEqual(plan.cells, {}, "every comparator built");
    assert.deepEqual(plan.columns.map(({ column }) => column), ["node", "Bun JIT", "Bun AOT"]);
    for (const { column, argv } of plan.columns) {
      assert.ok(argv.every((part) => !part.startsWith(repository)), `${column} names nothing in the repository: ${argv}`);
      const ran = run(argv, workspace.directory);
      assert.equal(ran.status, 0, `${column}: ${ran.stderr}`);
      assert.equal(ran.stdout, "hello, world\n", column);
    }
    assert.ok(!existsSync(marker), "no comparator ran the planted preload");
    // The control: the same Bun, run where the case sits, reads both planted files.
    const control = run([pins.bun, entry], repository);
    assert.equal(control.stdout, "hello, planted\n", control.stderr);
    assert.equal(readFileSync(marker, "utf8"), "ran\n");
  } finally {
    workspace.remove();
  }
});
