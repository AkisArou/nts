import {scriptedCommand,commandSample} from '../gate/command-observations-fixture.ts';
import assert from "node:assert/strict";
import { test } from "node:test";
import { readFileSync } from "node:fs";
import { stripTypeScriptTypes } from "node:module";
import { parse } from "acorn";
import { typedTimer } from "./typed-timer.ts";
import { parseMeasurement, buildCommand, buildFailure, coldStartup, launchCpu, ntsIdentity, oracleRun } from "./host-columns.ts";
import { chmodSync, rmSync, utimesSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { execFileSync } from "node:child_process";
import { gitArguments } from "../gate/git-arguments/main.ts";
import { sourceDigest } from "./source-identity.ts";
import { buildLauncher } from "./launcher.ts";
import { LAUNCH_PROTOCOL } from "./launch-cell.ts";
import { join } from "node:path";
import { writeFileSync } from "node:fs";
import {type activeCommand, COMPILE_CPU_BOUND_SECONDS} from "../gate/active-command.ts";
import {testScratch} from "../gate/test-scratch.ts";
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

test("a lane-filtered count's node oracle is one startup-protocol call, checked and never counted", async t => {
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
  const stopped=await buildCommand('/supplied-driver',[],root,{},supervise);
  assert.match(stopped.timeout??"",/process \d+ own CPU reached/);
  const cell=buildFailure(stopped);
  assert.equal(cell.status,"TIMED_OUT");
  assert.match(cell.reason??"",/^timed out building:/);
  assert.equal(cell.nanoseconds,null);
  const next=await buildCommand('/supplied-driver',['--next'],root,{},supervise);
  assert.equal(next.status,0,next.stderr);
  assert.equal(next.stdout,"next built");
});

test("an unmeasured comparator build keeps its hold instead of yielding a failure cell", async t => {
  const root=testScratch(t,"comparator-build-hold");
  const supervise:typeof activeCommand=async(command,_args,options)=>scriptedCommand(command,{...options,idleMs:200},[commandSample(200)]);
  await assert.rejects(()=>buildCommand("python3",["-c","import time; time.sleep(60)"],root,
    {},supervise),/build not measured:.*hung/);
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
