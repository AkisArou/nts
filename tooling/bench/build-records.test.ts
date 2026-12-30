import {linkFixtureInputs} from '../conformance/fixture-workspace.ts';
import {gitArguments} from "../gate/git-arguments/main.ts";
import {assertFramedSearch} from "../full-check/culprit-history-fixture.ts";
import {framedFailureIdentity} from "../gate/failure-identity.ts";
import {fixtureInput} from '../gate/reader-inputs/main.ts';
import {copyModuleClosure} from '../gate/module-closure-fixture.ts';
import {fixtureEnvironment} from "../gate/test-environment.ts";
import assert from "node:assert/strict";
import { chmodSync, existsSync, mkdirSync, readFileSync, readdirSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { spawn, spawnSync } from "node:child_process";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";
import { publishPin } from "../conformance/pin.ts";
import {gateEnvironment} from '../gate/canonical-environment.ts';
import {FIXED_AMBIENT} from '../gate/host-environment.ts';
import {ENVIRONMENT_CONTEXT} from '../differential/oracle-seal/main.ts';
import { testScratch } from "../gate/test-scratch.ts";
import { ownMemory, withoutHanded } from "../gate/test-memory.ts";
import { spawnTest } from "../gate/test-wait.ts";
import { UserBusUnreachableError } from "../gate/user-manager.ts";

/** The record the compile checks name in their lines; the comparison itself never reads it. */
const RECORD_FILE = "results/benchmarks/c/outcomes.tsv";

test("executable-size whole programs enter the ordinary build inventory pending on every backend", async () => {
  const { benchmarkCases } = await import("./case-inputs.ts");
  const { benchmarkInventory, parseBenchmarkRecord } = await import("./outcomes.ts");
  const root = fileURLToPath(new URL("../../", import.meta.url));
  const cases = benchmarkCases(root), products = ["size-hello", "size-json", "size-flight-planner"].map(name => "benchmarks/cases/" + name);
  for (const path of products) assert.ok(cases.includes(path), path);
  for (const backend of ["c", "llvm", "jvm"]) {
    const parsed = parseBenchmarkRecord(readFileSync(join(root, "results/benchmarks", backend, "outcomes.tsv"), "utf8"));
    // Model the pre-record inventory even after the nightly writer adds these
    // products. Other identities remain the record's own.
    const record = { ...parsed, rows: parsed.rows.filter(row => !products.includes(row.path)) };
    const expected = [...record.rows.map(({ path, scope, source, driver }) => ({ path, scope, source, driver })),
      ...products.map(path => ({ path, scope: "compile" as const, source: "a".repeat(64), driver: "b".repeat(64) }))];
    assert.deepEqual(benchmarkInventory(record, expected).map(row => row.path).sort(), [...products].sort());
  }
});

test("compile children use the canonical ambient environment and retain its owned handoff", async t => {
  const { compileEnvironment } = await import("./compile-producer.ts");
  const root = testScratch(t, "benchmark-record-environment");
  const home = join(root, "home"); mkdirSync(home);
  const launcher = { PATH: process.env.PATH, HOME: home, DBUS_SESSION_BUS_ADDRESS: process.env.DBUS_SESSION_BUS_ADDRESS, XDG_RUNTIME_DIR: process.env.XDG_RUNTIME_DIR,
    NODE_OPTIONS: "--trace-warnings", LD_PRELOAD: "/shell/not-an-input.so", FORCE_COLOR: "3", TZ: "Pacific/Honolulu", CFLAGS: "-Dbad", NTS_RC_NAIVE: "1" };
  const raw = compileEnvironment(launcher, root, "/compiler/nts");
  for (const [key, value] of Object.entries(FIXED_AMBIENT)) assert.equal(raw[key], value);
  for (const key of ["NODE_OPTIONS", "LD_PRELOAD", "CFLAGS", "NTS_RC_NAIVE"]) assert.equal(raw[key], undefined);
  assert.equal(raw.TMPDIR, join(root, "tmp")); assert.equal(raw.NTS_BIN, "/compiler/nts"); assert.equal(raw.NTS_CHECKERS, "1");
  const canonical = gateEnvironment(launcher, { run: root, owned: { NTS_GATE_STEP_SLICE: "owned-step.slice" } });
  const inherited = compileEnvironment(canonical.env, join(root, "unused"), "/compiler/other");
  assert.equal(inherited.NTS_GATE_STEP_SLICE, "owned-step.slice"); assert.equal(inherited.NTS_BIN, "/compiler/other");
  assert.equal(inherited.TMPDIR, canonical.env.TMPDIR);
  assert.equal(inherited.DBUS_SESSION_BUS_ADDRESS, launcher.DBUS_SESSION_BUS_ADDRESS);
  assert.ok(inherited[ENVIRONMENT_CONTEXT]);
});

test("compile observations retain defects and reject incomplete instruments", async () => {
  const { compileOutcome } = await import("./compile-producer.ts");
  const completed = (status = 0, stderr = "") => ({ status, signal: null, stdout: "", stderr, out: stderr, elapsedMs: 1 });
  assert.deepEqual(compileOutcome(completed(), "emit"), null);
  assert.deepEqual(compileOutcome({ ...completed(), stdout: 'NTS4001: out of memory', out: 'NTS4001: out of memory' }, "emit"), null,
    "generated code containing diagnostic-shaped data is not a compiler diagnostic");
  assert.deepEqual(compileOutcome(completed(0, "declined: NTS4001 shape at /scratch/case.ts:42"), "emit"),
    { kind: "refused", diagnostic: "declined: NTS4001 shape at <path>" });
  assert.equal(compileOutcome(completed(0, "NTS1001 property panicked is not supported"), "emit")?.kind, "refused", "a source name cannot hide a refusal");
  assert.deepEqual(compileOutcome(completed(1, "error: /scratch/program.c:21: invalid operand 37"), "link"),
    { kind: "build-failure", stage: "link", diagnostic: "error: <path> invalid operand N" });
  assert.deepEqual(compileOutcome(completed(101, "NTS1001 an earlier refusal\nthread 'main' (24) panicked at /compiler/foo.rs:17:3:\nbroken route\n"), "emit"),
    { kind: "build-failure", stage: "compiler-crash", diagnostic: "thread 'main' panicked: broken route" });
  assert.deepEqual(compileOutcome({ ...completed(), status: null, signal: "SIGABRT" }, "emit"),
    { kind: "build-failure", stage: "compiler-crash", diagnostic: "stopped by SIGABRT" });
  assert.throws(() => compileOutcome({ ...completed(), status: null, signal: "SIGABRT" }, "link"), /NOT MEASURED/);
  for (const result of [{ ...completed(), signal: "SIGKILL", status: null }, { ...completed(137) },
    { ...completed(1), memoryKilled: true }, completed(1, "the toolchain did not survive"),
    { ...completed(1), error: new Error("spawn failed") }, { ...completed(1), hung: "idle guard" }]) {
    assert.throws(() => compileOutcome(result, "emit"), /NOT MEASURED/);
  }
});

test("the compile CLI records one compile at a time and four at once alike, checks changed outcomes, and refuses non-pins and resource stops", async t => {
  const repository = fileURLToPath(new URL("../../", import.meta.url));
  const scratch = testScratch(t, "benchmark-record-cli");
  const root = join(scratch, "fixture");
  linkFixtureInputs(repository, root, ["node_modules"]);
  writeFileSync(join(root, "tsconfig.fixtures.json"), '{"compilerOptions":{"target":"ESNext","noEmit":true}}');
  for (const name of ["control", "subject", "root-coverage"]) {
    mkdirSync(join(root, "benchmarks/cases", name), { recursive: true });
    writeFileSync(join(root, "benchmarks/cases", name, "case.ts"), "export function run() { return 1; }");
  }
  writeFileSync(join(root, "benchmarks/cases/root-coverage/unimported.ts"), "export const sibling = 1;\n");
  copyModuleClosure([fixtureInput(new URL('./build-records.ts',import.meta.url),{dataNamespaces:{"benchmarks/cases":"benchmark compile CLI control"}})],root);
  assert.deepEqual(readdirSync(join(root,"benchmarks/cases")).sort(),["control","root-coverage","subject"]);
  const git = (args: string[]) => {
    const result = spawnSync("git", gitArguments(args), {env:fixtureEnvironment(t), cwd: root, encoding: "utf8" }); assert.equal(result.status, 0, result.stdout + result.stderr); return result.stdout.trim();
  };
  git(["init", "--quiet", "--initial-branch=main"]); git(["config", "user.name", "Fixture"]); git(["config", "user.email", "fixture@example.invalid"]);
  git(["add", "benchmarks", "tsconfig.fixtures.json"]); git(["-c", "core.hooksPath=/dev/null", "-c", "commit.gpgsign=false", "commit", "--quiet", "-m", "benchmark recorder fixture"]);
  const binary = join(scratch, "compiler");
  writeFileSync(binary, `#!/usr/bin/env node
const fs = require('node:fs'), path = require('node:path');
const [mode, project, ...args] = process.argv.slice(2);
const leaked = ['BENCH_SHELL_ONLY', 'NTS_RC_NAIVE'].filter(key => process.env[key]);
if (leaked.length) { console.error('NTS4999: shell-only settings reached the compiler: ' + leaked.join(', ')); process.exit(0); }
const testMode = 'normal';
if (testMode === 'kill') process.kill(process.pid, 'SIGKILL');
if (testMode === 'abort') process.kill(process.pid, 'SIGABRT');
if (testMode === 'crash') { console.error("thread 'main' panicked at /source/compiler.rs:27"); process.exit(101); }
const config = JSON.parse(fs.readFileSync(project, 'utf8'));
if (!config.include[0].endsWith('.ts') && fs.existsSync(path.join(config.include[0], 'unimported.ts'))) {
  console.error('NTS4001: unimported case sibling refused'); process.exit(0);
}
if (config.include[0].includes('/subject/') && testMode !== 'fixed') {
  console.error(testMode === 'different-refusal' ? 'NTS4001: different shape' : 'NTS4001: unsupported benchmark shape'); process.exit(0);
}
const output = args[args.indexOf('--out') + 1]; fs.mkdirSync(output, {recursive:true});
fs.writeFileSync(path.join(output, mode === 'emit-c' ? 'program.c' : mode === 'emit-llvm' ? 'program.ll' : 'Program.class'),
  mode === 'emit-c' ? 'int control(void) { return 1; }' : mode === 'emit-llvm' ? 'define i32 @control() { ret i32 1 }' : 'class');
`); chmodSync(binary, 0o755);
  const pinned = publishPin(binary, join(scratch, "pin"), { sha: git(["rev-parse", "HEAD"]), clean: true, applied: null });
  // The recorder reserves in a ledger of its own, against a reading of its own.
  const memoryDirectory = join(scratch, "memory"), ample = { availableKiB: 33554432, totalKiB: 64_000_000 };
  const memory = ownMemory(memoryDirectory, ample);
  const first = join(scratch, "first"), second = join(scratch, "second");
  const environment = (env: NodeJS.ProcessEnv, bin = pinned): NodeJS.ProcessEnv => {
    const selected = { ...withoutHanded(fixtureEnvironment(t)), NTS_BIN: bin, ...memory, TMPDIR: scratch, BENCH_SHELL_ONLY: "must be dropped", NTS_RC_NAIVE: "1", ...env };
    delete selected.NTS_GATE_STEP_RESULT; // A planted stop belongs to this fixture, never the outer tooling step.
    delete selected[ENVIRONMENT_CONTEXT]; delete selected.NTS_GATE_RUN_DIR;
    return selected;
  };
  const invoke = (mode: string, output: string, env: NodeJS.ProcessEnv = {}, bin = pinned, extra: string[] = [], hostStateReceipt?: false) => spawnTest(process.execPath,
    ["tooling/bench/build-records.ts", mode, "--output", output, ...extra], { cwd: root, encoding: "utf8", maxBuffer: 8 << 20,
      env: environment(env, bin), hostStateReceipt });
  const bare = invoke("--record", join(scratch, "bare"), {}, binary);
  assert.equal(bare.status, 124, bare.stdout + bare.stderr); assert.match(bare.stderr, /clean, unpatched pin/);
  assert.equal(existsSync(join(scratch, "bare/c/outcomes.tsv")), false);
  // One compile at a time and four at once write the same rows, byte for byte,
  // and each record holds the other's compiles.
  for (const [output, jobs] of [[first, "1"], [second, "4"]] as const) {
    const result = invoke("--record", output, {}, pinned, ["--jobs", jobs]); assert.equal(result.status, 0, result.stdout + result.stderr);
  }
  for (const backend of ["c", "llvm", "jvm"]) assert.equal(readFileSync(join(first, backend, "outcomes.tsv"), "utf8"), readFileSync(join(second, backend, "outcomes.tsv"), "utf8"));
  for (const [record, jobs] of [[first, "4"], [second, "1"]] as const) {
    const held = invoke("--check", record, {}, pinned, ["--jobs", jobs]); assert.equal(held.status, 0, held.stdout + held.stderr);
    assert.match(held.stdout, /; 0 changed outcomes, 0 accepted, 0 pending$/m);
  }
  const unreachable = join(scratch, "unreachable");
  mkdirSync(unreachable);
  writeFileSync(join(unreachable, "busctl"), "#!/bin/sh\nprintf '%s\\n' 'Call failed: Connection timed out' >&2\nexit 1\n", { mode: 0o755 });
  const missingBus = { PATH: unreachable + ":" + process.env.PATH };
  const options = ["--backend", "c"];
  assert.throws(() => invoke("--record", join(scratch, "bus-held"), missingBus, pinned, options),
    (error: unknown) => error instanceof UserBusUnreachableError && /busctl --user call .*StartTransientUnit/.test(error.message));
  const observedBus = invoke("--record", join(scratch, "bus-opt-out"), missingBus, pinned, options, false);
  assert.equal(observedBus.status, 124, observedBus.stdout + observedBus.stderr);
  assert.match(observedBus.stderr, /benchmark NOT MEASURED: .*systemd user bus unreachable/);
  const { parseBenchmarkRecord } = await import("./outcomes.ts");
  const scope = parseBenchmarkRecord(readFileSync(join(first, "c/outcomes.tsv"), "utf8"));
  const control = scope.rows.find(row => row.path.endsWith("/control"))!;
  assert.equal(control.outcome.kind, "pass", `the memory scope resurrected a shell-only compiler setting: ${JSON.stringify(control.outcome)}`);
  assert.equal(scope.rows.find(row => row.path.endsWith("/root-coverage"))!.outcome.kind, "refused",
    "the compile scope retains benches.sh's whole-directory roots, including an unimported sibling");
  const reproduced = invoke("--check", first); assert.equal(reproduced.status, 0, reproduced.stdout + reproduced.stderr);
  function changedCompiler(mode: "fixed" | "kill" | "abort" | "different-refusal") {
    const source = join(scratch, `${mode}-compiler`); writeFileSync(source, readFileSync(binary, "utf8").replace("const testMode = 'normal';", `const testMode = '${mode}';`)); chmodSync(source, 0o755);
    return publishPin(source, join(scratch, `${mode}-pin`), { sha: git(["rev-parse", "HEAD"]), clean: true, applied: null });
  }
  const fixedPin = changedCompiler("fixed");
  const moved = invoke("--check", first, {}, fixedPin); assert.equal(moved.status, 0, moved.stdout + moved.stderr);
  assert.match(moved.stdout, /^c improved, record pending: benchmarks\/cases\/subject in \S+: \{"kind":"refused".*\} -> \{"kind":"pass"\}$/m, "an improvement passes and is listed");
  assert.doesNotMatch(moved.stdout, /nts failure identity/);
  const fixedRecord = join(scratch, "fixed-record");
  assert.equal(invoke("--record", fixedRecord, {}, fixedPin).status, 0);
  const regressed = invoke("--check", fixedRecord); assert.equal(regressed.status, 1, regressed.stdout + regressed.stderr);
  assert.match(regressed.stdout, /^c REGRESSED benchmarks\/cases\/subject: /m, "a regression still fails");
  // A copy of a record with one line changed, to hold pending and stale cases.
  const variant = (name: string, edit: (backend: string, text: string) => string, base = first) => {
    for (const backend of ["c", "llvm", "jvm"]) {
      mkdirSync(join(scratch, name, backend), { recursive: true });
      writeFileSync(join(scratch, name, backend, "outcomes.tsv"), edit(backend, readFileSync(join(base, backend, "outcomes.tsv"), "utf8")));
    }
    return join(scratch, name);
  };
  const without = (path: string) => (backend: string, text: string) => backend === "c" ? text.split("\n").filter(line => !line.startsWith(path + "\t")).join("\n") : text;
  const waiting = invoke("--check", variant("pending", without("benchmarks/cases/subject")));
  assert.equal(waiting.status, 0, waiting.stdout + waiting.stderr);
  assert.match(waiting.stdout, /^c pending: benchmarks\/cases\/subject is not recorded in \S*pending\/c\/outcomes\.tsv yet$/m);
  assert.doesNotMatch(waiting.stdout, /^c benchmarks\/cases\/subject: /m, "a pending case is not measured at landing");
  assert.match(waiting.stdout, /^llvm benchmarks\/cases\/subject: refused$/m, "a recorded case is");
  const sameRed = invoke("--check", variant("regression-with-pending", without("benchmarks/cases/control"), fixedRecord));
  assert.equal(sameRed.status, 1, sameRed.stdout + sameRed.stderr);
  assert.match(sameRed.stdout, /^c pending: benchmarks\/cases\/control /m);
  const differentRed = invoke("--check", fixedRecord, {}, changedCompiler("different-refusal"));
  assert.equal(differentRed.status, 1, differentRed.stdout + differentRed.stderr);
  const killPin = changedCompiler("kill");
  const incompleteRed = invoke("--check", fixedRecord, {}, killPin);
  assert.equal(incompleteRed.status, 124, incompleteRed.stdout + incompleteRed.stderr);
  assert.doesNotMatch(incompleteRed.stdout, /nts failure identity/);
  const regressionRows = (diagnostic: string) => ["c", "llvm", "jvm"].map(backend => [
    "REGRESSED", backend, "benchmarks/cases/subject", '{"kind":"pass"}', JSON.stringify({kind: "refused", diagnostic}),
  ]);
  assert.deepEqual(framedFailureIdentity("benches", differentRed.stdout),
    regressionRows("NTS4001: different shape").map(row => JSON.stringify(row)).sort());
  assertFramedSearch("benches", regressed.stdout, sameRed.stdout, differentRed.stdout, incompleteRed.stdout,
    regressionRows("NTS4001: unsupported benchmark shape"));
  // A recorded compile timeout is not measured by a check: compiling only, it
  // cannot get worse, and it would cost its whole bound on every run.
  const timedOut = (backend: string, text: string) => backend === "c" ? text.split("\n").map(line => line.startsWith("benchmarks/cases/control\t")
    ? line.replace('"outcome":{"kind":"pass"}', '"outcome":{"kind":"timeout","stage":"compile"}') : line).join("\n") : text;
  const kept = invoke("--check", variant("timeout", timedOut));
  assert.equal(kept.status, 0, kept.stdout + kept.stderr);
  assert.match(kept.stdout, /^c benchmarks\/cases\/control: timeout, as recorded; a check does not measure it again$/m);
  assert.doesNotMatch(kept.stdout, /^c improved, record pending: benchmarks\/cases\/control /m, "measured, the fake compiler's pass would show");
  assert.match(kept.stdout, /^llvm benchmarks\/cases\/control: pass$/m, "the other backends' rows are measured");
  // The compiles of a case at its bound in some backend's record start first, whatever its path.
  const slowSubject = (backend: string, text: string) => backend === "c" ? text.split("\n").map(line => line.startsWith("benchmarks/cases/subject\t")
    ? line.replace(/"outcome":\{[^}]*\}/, '"outcome":{"kind":"timeout","stage":"compile"}') : line).join("\n") : text;
  const slowFirst = invoke("--check", variant("slow-first", slowSubject), {}, pinned, ["--jobs", "1"]);
  assert.equal(slowFirst.status, 0, slowFirst.stdout + slowFirst.stderr);
  assert.deepEqual(slowFirst.stdout.split("\n").filter(line => /^(?:c|llvm|jvm) benchmarks\/cases\/[\w-]+: [a-z-]+$/.test(line)).slice(0, 2),
    ["llvm benchmarks/cases/subject: refused", "jvm benchmarks/cases/subject: refused"], slowFirst.stdout);
  const staleRow = (backend: string, text: string) => backend === "c" ? text + text.split("\n")[1]!.replace("benchmarks/cases/control", "benchmarks/cases/deleted") + "\n" : text;
  const stale = invoke("--check", variant("stale", staleRow)); assert.equal(stale.status, 124, stale.stdout + stale.stderr);
  assert.match(stale.stderr, /recorded benchmark scope gone missing: benchmarks\/cases\/deleted compile/, "a row whose case is gone still fails");
  // The full check's writer: pending and improved rows only, from a clean pin and a clean comparison.
  const writer = variant("writer", without("benchmarks/cases/root-coverage"));
  const original = Object.fromEntries(["c", "llvm", "jvm"].map(backend => [backend, readFileSync(join(writer, backend, "outcomes.tsv"), "utf8")]));
  const notPinned = invoke("--record-pending", writer, {}, binary); assert.equal(notPinned.status, 124, notPinned.stdout + notPinned.stderr);
  assert.match(notPinned.stderr, /--record-pending requires a clean, unpatched pin/);
  const untouched = readFileSync(join(fixedRecord, "c/outcomes.tsv"), "utf8");
  const blocked = invoke("--record-pending", fixedRecord); assert.equal(blocked.status, 1, blocked.stdout + blocked.stderr);
  assert.match(blocked.stdout, /not recorded: 3 recorded outcome\(s\) changed/, "a regression blocks every write");
  assert.doesNotMatch(blocked.stdout, /nts failure identity/);
  assert.equal(readFileSync(join(fixedRecord, "c/outcomes.tsv"), "utf8"), untouched);
  const recorded = invoke("--record-pending", writer, {}, fixedPin); assert.equal(recorded.status, 0, recorded.stdout + recorded.stderr);
  for (const backend of ["c", "llvm", "jvm"]) {
    const before = original[backend]!.split("\n"), after = readFileSync(join(writer, backend, "outcomes.tsv"), "utf8").split("\n");
    const subject = after.find(line => line.startsWith("benchmarks/cases/subject\t"))!;
    assert.match(subject, /"outcome":\{"kind":"pass"\}/, `${backend}: the improved row is rewritten`);
    const rest = (lines: string[]) => lines.filter(line => !line.startsWith("benchmarks/cases/subject\t") && !(backend === "c" && line.startsWith("benchmarks/cases/root-coverage\t")));
    assert.deepEqual(rest(after), rest(before), `${backend}: every other line stays byte for byte`);
    assert.equal(after.some(line => line.startsWith("benchmarks/cases/root-coverage\t")), true, `${backend}: the pending row is written`);
  }
  const written = Object.fromEntries(["c", "llvm", "jvm"].map(backend => [backend, readFileSync(join(writer, backend, "outcomes.tsv"), "utf8")]));
  const again = invoke("--record-pending", writer, {}, fixedPin); assert.equal(again.status, 0, again.stdout + again.stderr);
  for (const backend of ["c", "llvm", "jvm"]) assert.equal(readFileSync(join(writer, backend, "outcomes.tsv"), "utf8"), written[backend], "nothing pending changes nothing");
  const killed = invoke("--record", join(scratch, "killed"), {}, killPin);
  assert.equal(killed.status, 124, killed.stdout + killed.stderr); assert.match(killed.stderr, /NOT MEASURED/);
  assert.equal(existsSync(join(scratch, "killed/c/outcomes.tsv")), false, "a killed emitter publishes no record");
  const aborted = invoke("--record", join(scratch, "aborted"), {}, changedCompiler("abort"));
  assert.equal(aborted.status, 0, aborted.stdout + aborted.stderr);
  const crash = parseBenchmarkRecord(readFileSync(join(scratch, "aborted/c/outcomes.tsv"), "utf8")).rows[0]!.outcome;
  assert.equal(crash.kind, "build-failure");
  assert.ok(crash.kind === "build-failure"); assert.equal(crash.stage, "compiler-crash");
  ownMemory(memoryDirectory, { ...ample, availableKiB: 0 });
  const heldOutput = join(scratch, "held"), held = spawn(process.execPath, ["tooling/bench/build-records.ts", "--record", "--backend", "c", "--output", heldOutput],
    { cwd: root, env: environment({}), stdio: ["ignore", "pipe", "pipe"] });
  let observed = "", resumed = false;
  held.stdout.on("data", bytes => { observed += bytes; });
  held.stderr.on("data", bytes => {
    observed += bytes;
    if (!resumed && /memory: .* waits \(/.test(observed)) { resumed = true; ownMemory(memoryDirectory, ample); }
  });
  const status = await new Promise<number | null>((resolve, reject) => { held.once("error", reject); held.once("close", resolve); });
  assert.ok(resumed, observed); assert.equal(status, 0, observed);
  assert.ok(existsSync(join(heldOutput, "c/outcomes.tsv")), "a serial recorder stays alive while it waits its turn in the line, and then records normally");
  const directories = readdirSync(scratch).filter(name => name.startsWith("compile-")); assert.deepEqual(directories, [], "every run removes its scratch tree");
});

test("recorded compile cells execute every backend and expose outcome movement", async t => {
  const { observeCompile } = await import("./compile-producer.ts");
  const { checkCompileRecord } = await import("./build-records.ts");
  const { serializeBenchmarkRecord, parseBenchmarkRecord } = await import("./outcomes.ts");
  const root = testScratch(t, "benchmark-record-run");
  const path = "benchmarks/cases/control", project = join(root, "tsconfig.json"); writeFileSync(project, "{}");
  const calls: string[][] = [];
  let refused = false;
  const command = async (binary, args) => {
    calls.push([binary, ...args]);
    const output = args[args.indexOf("--out") + 1];
    if (args[0] === "emit-c") { mkdirSync(output, { recursive: true }); writeFileSync(join(output, "program.c"), "/* generated */"); }
    if (args[0] === "emit-llvm") { mkdirSync(output, { recursive: true }); writeFileSync(join(output, "program.ll"), "; IR"); }
    if (args[0] === "emit-jvm") { mkdirSync(output, { recursive: true }); writeFileSync(join(output, "Program.class"), "class bytes"); }
    const stderr = refused && args[0]?.startsWith("emit-") ? "NTS4001: unsupported shape" : "";
    return { status: 0, signal: null, stdout: args[0] === "emit-llvm" ? "; IR" : "", stderr, out: stderr, elapsedMs: 1 };
  };
  for (const backend of ["c", "llvm", "jvm"] as const) {
    const out = join(root, backend);
    assert.deepEqual(await observeCompile({ backend, project, output: out, binary: "nts", root, env: {}, command }), { kind: "pass" });
    if (backend === "llvm") assert.equal(readFileSync(join(out, "program.ll"), "utf8"), "; IR");
    const row = { path, scope: "compile" as const, source: "1".repeat(64), driver: "2".repeat(64), outcome: { kind: "pass" as const } };
    const record = parseBenchmarkRecord(serializeBenchmarkRecord({ metadata: { version: 1, backend, commit: "a".repeat(40), compiler: "b".repeat(16), harness: "c".repeat(16), under: "benchmarks/cases", scopes: ["compile"] }, rows: [row] }));
    assert.deepEqual(checkCompileRecord(record, [row], RECORD_FILE), { changed: [], accepted: [] });
    refused = true;
    const outcome = await observeCompile({ backend, project, output: out, binary: "nts", root, env: {}, command });
    assert.equal(outcome.kind, "refused");
    assert.equal(checkCompileRecord(record, [{ ...row, outcome }], RECORD_FILE).changed.length, 1, "a pass that refuses now is a regression");
    const held = parseBenchmarkRecord(serializeBenchmarkRecord({ ...record, rows: [{ ...row, outcome }] }));
    assert.deepEqual(checkCompileRecord(held, [{ ...row, outcome }], RECORD_FILE), { changed: [], accepted: [] });
    const fixed = checkCompileRecord(held, [row], RECORD_FILE);
    assert.equal(fixed.changed.length, 0, "a fix passes");
    assert.deepEqual(fixed.accepted.map(({ row }) => row), [row], "and is listed for the full check to record");
    const unrecorded = { ...row, path: "benchmarks/cases/new" };
    assert.deepEqual(checkCompileRecord(held, [{ ...row, outcome }, unrecorded], RECORD_FILE), { changed: [], accepted: [] }, "a case with no row is pending");
    refused = false;
  }
  assert.ok(calls.some(row => row[1] === "emit-c" && row.includes("--rc")));
  assert.ok(calls.some(row => row[1] === "emit-llvm" && row.includes("--rc")));
  assert.ok(calls.some(row => row[1] === "emit-jvm"));
  assert.ok(calls.some(row => row.includes("-Werror") && row.includes("-DNTS_PROVIDER_RC")));
  assert.ok(calls.some(row => row.includes("-x") && row.includes("ir")));
});

test("case identities cover resolved options, roots, sources and data independently of config syntax and scratch paths", async t => {
  const { benchmarkIdentities } = await import("./case-inputs.ts");
  const root = testScratch(t, "benchmark-record-identity");
  const a = "benchmarks/cases/control", b = "benchmarks/cases/subject";
  for (const path of [a, b, "benchmarks/common", "scratch-a", "scratch-b"]) mkdirSync(join(root, path), { recursive: true });
  writeFileSync(join(root, "tsconfig.fixtures.json"), JSON.stringify({ compilerOptions: { target: "ESNext", noEmit: true } }));
  writeFileSync(join(root, a, "case.ts"), "export function run() { return 1; }");
  writeFileSync(join(root, b, "case.ts"), "import { input } from '../../common/input.ts'; export function run() { return input; }");
  writeFileSync(join(root, "benchmarks/common/input.ts"), "export const input = 1;");
  writeFileSync(join(root, b, "data.txt"), "data one");
  const identity = () => benchmarkIdentities(root, [a, b], join(root, "scratch-a"));
  const original = await identity();
  assert.deepEqual(await benchmarkIdentities(root, [b, a], join(root, "scratch-b")), new Map([...original].reverse()));
  const base = join(root, "tsconfig.fixtures.json");
  // These are paths in the private fixture, not this tree's gate inputs.
  const excludes = ["tooling", "node_modules"].map(directory => ["${configDir}", directory, "**", "*"].join("/"));
  writeFileSync(base, '{\n// configuration documentation\n"exclude":' + JSON.stringify(excludes) + ',"compilerOptions":{"noEmit":true,"target":"ESNext"}\n}\n');
  assert.deepEqual(await identity(), original, "comments, option order and an irrelevant inherited exclude do not change inputs");
  writeFileSync(base, JSON.stringify({ compilerOptions: { target: "ESNext", noEmit: true, strictNullChecks: true } }));
  assert.notEqual((await identity()).get(a), original.get(a), "an option changes identity even when the source graph stays the same");
  writeFileSync(base, JSON.stringify({ compilerOptions: { target: "ESNext", noEmit: true } }));
  writeFileSync(join(root, a, "case.ts"), "export function run() { return 2; }");
  assert.notEqual((await identity()).get(a), original.get(a), "case source contents remain an input");
  writeFileSync(join(root, a, "case.ts"), "export function run() { return 1; }");
  const own = join(root, b, "tsconfig.json");
  writeFileSync(own, JSON.stringify({ extends: "../../../tsconfig.fixtures.json", files: ["case.ts"] }));
  assert.deepEqual(await identity(), original, "an equivalent explicit config is not extra case data");
  writeFileSync(own, '{// own config comment\n"extends":"../../../tsconfig.fixtures.json","files":["case.ts"],"exclude":["unused/**/*"]}');
  assert.deepEqual(await identity(), original, "case-local config syntax is not source data either");
  writeFileSync(own, JSON.stringify({ extends: "../../../tsconfig.fixtures.json", files: ["case.ts", "../../common/input.ts"] }));
  assert.notEqual((await identity()).get(b), original.get(b), "root membership matters even when both source files were already loaded");
  writeFileSync(own, JSON.stringify({ extends: "../../../tsconfig.fixtures.json", files: ["case.ts"] }));
  // Oracle populations do not decide a compile result; ordinary local data still does.
  const domain = join(root, b, "case.domains.json");
  writeFileSync(domain, JSON.stringify({ version: 1, functions: { run: { n: { min: 0, max: 2 } } } }));
  assert.deepEqual(await identity(), original, "adding an oracle-only domain preserves compile identities");
  writeFileSync(domain, JSON.stringify({ version: 1, functions: { run: { n: { min: 0, max: 1 } } } }));
  assert.deepEqual(await identity(), original, "editing an oracle-only domain preserves compile identities");
  writeFileSync(join(root, "benchmarks/common/input.ts"), "export const input = 2;");
  const changedImport = await identity(); assert.equal(changedImport.get(a), original.get(a)); assert.notEqual(changedImport.get(b), original.get(b));
  writeFileSync(join(root, b, "data.txt"), "data two");
  assert.notEqual((await identity()).get(b), changedImport.get(b));
  writeFileSync(join(root, "tsconfig.fixtures.json"), JSON.stringify({ compilerOptions: { target: "ES2022", noEmit: true } }));
  assert.notEqual((await identity()).get(a), original.get(a));
  // An explicit compiler import changes the role: it is then source data.
  writeFileSync(join(root, "tsconfig.fixtures.json"), JSON.stringify({compilerOptions:{target:"ESNext",module:"ESNext",moduleResolution:"bundler",resolveJsonModule:true,noEmit:true}}));
  writeFileSync(join(root,b,"case.ts"), "import domain from './case.domains.json' with {type:'json'}; export function run(){return domain.version;}");
  const importedDomain=(await identity()).get(b);
  writeFileSync(domain, JSON.stringify({version:2}));
  assert.notEqual((await identity()).get(b),importedDomain,"an actually imported sidecar stays in the compiler's checked input graph");
});

test("compile cells run on their lanes at once, come back in their order, and stop at the first that throws", async () => {
  const { runCells } = await import("./run-cells.ts");
  type Outcome = import("./outcomes.ts").BenchmarkOutcome;
  const cells = ["a", "b", "c", "d"].map(name => ({ path: `benchmarks/cases/${name}`, backend: "c" as const }));
  const name = (cell: { path: string }) => cell.path.slice("benchmarks/cases/".length);
  const outcome: Record<string, Outcome> = { a: { kind: "pass" }, b: { kind: "timeout", stage: "compile" },
    c: { kind: "refused", diagnostic: "NTS1001 a shape" }, d: { kind: "pass" } };
  // a compiles until b has timed out and c has started on b's lane: a compile
  // past its bound is recorded beside one still running, and its lane goes on.
  const started: string[] = [], ended: string[] = [];
  const bEnded = Promise.withResolvers<void>(), cStarted = Promise.withResolvers<void>();
  let running = 0, most = 0;
  const outcomes = await runCells(cells, 2, async (cell, lane) => {
    started.push(`${name(cell)} on lane ${lane}`); running += 1; most = Math.max(most, running);
    try {
      if (name(cell) === "a") await Promise.all([bEnded.promise, cStarted.promise]);
      if (name(cell) === "c") cStarted.resolve();
      return outcome[name(cell)]!;
    } finally { running -= 1; }
  }, { ended: cell => { ended.push(name(cell)); if (name(cell) === "b") bEnded.resolve(); } });
  assert.deepEqual(outcomes, cells.map(cell => outcome[name(cell)]), "the outcomes come back in the cells' order");
  assert.equal(most, 2, "never more compiles at once than lanes");
  assert.deepEqual(started.slice(0, 3), ["a on lane 0", "b on lane 1", "c on lane 1"]);
  assert.ok(ended.indexOf("b") < ended.indexOf("a"), `the timeout is recorded while a still compiles: ${ended.join(", ")}`);
  // A compile that throws stops the feed: the one running beside it ends, and nothing after them starts.
  const tried: string[] = [], bThrown = Promise.withResolvers<void>();
  await assert.rejects(runCells(cells, 2, async cell => {
    tried.push(name(cell));
    if (name(cell) === "a") await bThrown.promise;
    if (name(cell) === "b") { bThrown.resolve(); throw new Error("benchmark NOT MEASURED: b"); }
    return outcome[name(cell)]!;
  }), /benchmark NOT MEASURED: b/);
  assert.deepEqual(tried, ["a", "b"], "no cell starts after the one that threw");
});

test("a token error stops dispatch and drains an already running cell before returning", async () => {
  const { runCells } = await import("./run-cells.ts");
  const cells = ["a", "b", "c"].map(path => ({ path, backend: "c" }));
  const started = Promise.withResolvers<void>(), stopped = Promise.withResolvers<void>();
  const tried: string[] = [];
  let drained = false;
  await assert.rejects(runCells(cells, 2, async cell => {
    tried.push(cell.path);
    started.resolve();
    await stopped.promise;
    drained = true;
  }, { token: async (cell, signal) => {
    if (cell.path === "a") return () => {};
    await started.promise;
    signal.addEventListener("abort", () => stopped.resolve(), { once: true });
    throw Error("benchmark token failed");
  } }), /benchmark token failed/);
  assert.deepEqual(tried, ["a"]);
  assert.equal(drained, true);
});

test("the records job is one key whatever its lanes, so every run's peak measures the next", async () => {
  const { recordsJob } = await import("./build-records.ts");
  assert.deepEqual([recordsJob(1, "one"), recordsJob(4, "four")], [
    { key: "bench-compile-records", what: "one (1 lane)" },
    { key: "bench-compile-records", what: "four (4 lanes)" },
  ]);
});

test("a launch case is a benchmark case: its compile cells are enumerated and land pending, not measured at a check", async () => {
  const { benchmarkCases } = await import("./case-inputs.ts");
  const { benchmarkInventory, parseBenchmarkRecord } = await import("./outcomes.ts");
  const root = fileURLToPath(new URL("../..", import.meta.url));
  const cases = benchmarkCases(root), launches = cases.filter(path => existsSync(join(root, path, "launch.json")));
  assert.deepEqual(launches, [
    ...[10, 12, 14].map(input => `benchmarks/cases/rss-clbg-binary-trees-${input}`),
    ...[8192, 16384, 32768].map(input => `benchmarks/cases/rss-clbg-fasta-${input}`),
    ...[8192, 16384, 32768].map(input => `benchmarks/cases/rss-clbg-k-nucleotide-${input}`),
    "benchmarks/cases/startup-builtins", "benchmarks/cases/startup-empty", "benchmarks/cases/startup-hello",
    "benchmarks/cases/size-hello", "benchmarks/cases/size-json", "benchmarks/cases/size-flight-planner",
  ].sort());
  for (const backend of ["c", "llvm", "jvm"]) {
    const record = parseBenchmarkRecord(readFileSync(join(root, "results/benchmarks", backend, "outcomes.tsv"), "utf8"));
    const recorded = new Set(record.rows.map(row => row.path));
    // A case with no row is pending; the full check writes it after landing.
    const pending = benchmarkInventory({ ...record, rows: record.rows.filter(row => row.scope === "compile") },
      cases.map(path => ({ path, scope: "compile" as const, source: recorded.has(path) ? record.rows.find(row => row.path === path)!.source : "0".repeat(64), driver: record.rows[0]!.driver })))
      .map(row => row.path);
    for (const path of launches) assert.ok(recorded.has(path) || pending.includes(path), `${backend} ${path} is recorded or pending`);
  }
});

test("identity-only CLI holds compile rows without compiler work and leaves new cases pending",async t=>{
  const root=testScratch(t,"benchmark-identity-cli"),records=join(root,"records"),scratch=join(root,"temporary");
  mkdirSync(scratch);
  const write=(path:string,body:string)=>{const file=join(root,path);mkdirSync(join(file,".."),{recursive:true});writeFileSync(file,body);};
  mkdirSync(join(root,'benchmarks/cases'),{recursive:true});
  const placed=copyModuleClosure([fixtureInput(new URL('./build-records.ts',import.meta.url),{dataNamespaces:{'benchmarks/cases':'identity-only compile record control'}})],root);
  write("tsconfig.fixtures.json",JSON.stringify({compilerOptions:{types:[],target:"ESNext",module:"ESNext",moduleResolution:"bundler",noEmit:true}}));
  write("benchmarks/cases/control/case.ts","export function run(){return 1;}\n");
  write("benchmarks/cases/subject/case.ts","import {input} from '../../../runtime/control.ts';export function run(){return input;}\n");
  write("runtime/control.ts","export const input=1;\n");
  assert.deepEqual(readdirSync(join(root,'benchmarks/cases')).sort(),['control','subject'],'the fixture has no production case population');
  assert.ok(placed.includes('tooling/bench/build-records.ts'));
  linkFixtureInputs(fileURLToPath(new URL('../../',import.meta.url)),root,["node_modules"]);
  const {benchmarkIdentities,CASE_INPUTS}=await import('./case-inputs.ts'),{compileKey,COMPILE_KEY_INPUTS}=await import('./compile-producer.ts');
  const {moduleGraph}=await import('../gate/module-closure.ts');
  const {pathToFileURL}=await import('node:url');
  const validateCases=()=>{const graph=moduleGraph({sourceRoot:root,generatedTemporaryParent:join(root,'declarations')});
    try{return graph.describe([{...CASE_INPUTS,url:pathToFileURL(join(root,'benchmarks/cases/'))}]);}finally{graph.close();}};
  assert.ok(validateCases().moduleFiles.includes('benchmarks/cases/subject/case.ts'));
  write('benchmarks/cases/control/tsconfig.json','{broken');assert.throws(validateCases,/cannot be parsed/);rmSync(join(root,'benchmarks/cases/control/tsconfig.json'));
  const {serializeBenchmarkRecord}=await import('./outcomes.ts');
  const setup=join(root,'initial-configs');mkdirSync(setup);
  const paths=['benchmarks/cases/control','benchmarks/cases/subject'],identities=await benchmarkIdentities(root,paths,setup),driver=compileKey(root);
  for(const backend of ['c','llvm','jvm'] as const)write(`records/${backend}/outcomes.tsv`,serializeBenchmarkRecord({metadata:{version:1,backend,commit:'a'.repeat(40),compiler:'b'.repeat(16),harness:driver.slice(0,16),under:'benchmarks/cases',scopes:['compile']},rows:paths.map(path=>({path,scope:'compile',source:identities.get(path)!,driver,outcome:{kind:'pass'}}))}));
  const before=new Map(['c','llvm','jvm'].map(backend=>[backend,readFileSync(join(records,backend,'outcomes.tsv'))]));
  const marker=join(root,'compiler-started'),bin=join(root,'bin');mkdirSync(bin);
  const trap=join(bin,'trap.cjs');writeFileSync(trap,`#!${process.execPath}\nrequire('node:fs').writeFileSync(${JSON.stringify(marker)},'started');process.exit(97);\n`,{mode:0o755});
  for(const name of ['nts','clang','cc','clang++'])symlinkSync(trap,join(bin,name));
  // The count acceptances' driver check reads accepted main and the candidate through Git.
  const realGit=process.env.PATH!.split(':').map(dir=>join(dir,'git')).find(file=>existsSync(file));
  assert.ok(realGit,'git is on the test PATH');symlinkSync(realGit,join(bin,'git'));
  const env=fixtureEnvironment(t,{NTS_BIN:undefined,PATH:bin,TMPDIR:scratch});
  const git=(...args:string[])=>{const result=spawnSync('git',gitArguments(['-c','core.hooksPath=/dev/null','-c','commit.gpgsign=false','-c','user.name=Fixture','-c','user.email=fixture@example.invalid',...args]),{cwd:root,env:fixtureEnvironment(t),encoding:'utf8'});
    assert.equal(result.status,0,result.stdout+result.stderr);return result.stdout.trim();};
  git('init','--quiet','--initial-branch=main');git('add','tooling','benchmarks');git('commit','--quiet','-m','accepted main');
  const run=()=>spawnSync(process.execPath,['tooling/bench/build-records.ts','--check-identities','--output',records],{cwd:root,env,encoding:'utf8'});
  const green=(pending:number)=>{const result=run();assert.equal(result.status,0,result.stdout+result.stderr);assert.match(result.stdout,new RegExp(`6 current compile identities, ${pending} pending; compiled nothing`));assert.equal(existsSync(marker),false);};
  const red=(reason:RegExp)=>{const result=run();assert.equal(result.status,1,result.stdout+result.stderr);assert.match(result.stderr,reason);assert.equal(existsSync(marker),false);};
  green(0);
  write('compiler/core/src/identity-only-control.rs','// Different compiler implementation is provenance, not compile validity.\n');green(0);
  write('benchmarks/cases/new/case.ts','export function run(){return 3;}\n');assert.ok(validateCases().moduleFiles.includes('benchmarks/cases/new/case.ts'));green(3);
  write('benchmarks/cases/subject/case.domains.json','{"version":1}');green(3);
  for(const [path,body] of [
    ['benchmarks/cases/control/case.ts','export function run(){return 2;}\n'],
    ['runtime/control.ts','export const input=2;\n'],
    ['benchmarks/cases/subject/data.txt','changed local data'],
    ['tsconfig.fixtures.json',JSON.stringify({compilerOptions:{target:'ES2022',module:'ESNext',moduleResolution:'bundler',noEmit:true}})],
  ] as const){
    const file=join(root,path),old=existsSync(file)?readFileSync(file):undefined;write(path,body);red(/benchmark source changed/);
    if(old)writeFileSync(file,old);else rmSync(file);
  }
  for(const path of COMPILE_KEY_INPUTS){
    const file=join(root,path),old=readFileSync(file);writeFileSync(file,Buffer.concat([old,Buffer.from('\n// changed driver input\n')]));red(/benchmark driver changed/);writeFileSync(file,old);
  }
  const source=join(root,'benchmarks/cases/control/case.ts'),bytes=readFileSync(source);rmSync(source);red(/recorded benchmark scope gone missing/);writeFileSync(source,bytes);
  const file=join(records,'llvm/outcomes.tsv'),old=readFileSync(file);writeFileSync(file,'malformed');red(/benchmark|record/);writeFileSync(file,old);
  writeFileSync(file,old.toString().replace('"backend":"llvm"','"backend":"c"'));red(/foreign benchmark backend/);writeFileSync(file,old);
  for(const [backend,body] of before)assert.deepEqual(readFileSync(join(records,backend,'outcomes.tsv')),body,'the check never publishes records');
  assert.deepEqual(readdirSync(scratch),[],'temporary configs are removed after positive and negative runs');
  const entry=join(root,'tooling/bench/build-records.ts'),original=readFileSync(entry,'utf8'),packet=join(root,'private-instrument.json');
  const anchor='const paths=benchmarkCases(ROOT),identities=await benchmarkIdentities(ROOT,paths,scratch),driver=compileKey(ROOT);';
  assert.ok(original.includes(anchor));
  writeFileSync(entry,original.replace(anchor,'throw new TypeError("injected identity programming defect");'+anchor));
  const broken=spawnSync(process.execPath,['tooling/bench/build-records.ts','--check-identities','--output',records],{cwd:root,env:fixtureEnvironment(t,{...env,NTS_GATE_STEP:'benchmark-identities',NTS_GATE_STEP_ATTEMPT:'programming-error',NTS_GATE_STEP_RESULT:packet}),encoding:'utf8'});
  assert.equal(broken.status,124,broken.stdout+broken.stderr);assert.match(broken.stderr,/injected identity programming defect/);
  const failure=JSON.parse(readFileSync(packet,'utf8'));assert.equal(failure.verdict,'INSTRUMENT');assert.equal(failure.kind,'tooling-setup');
  assert.equal(failure.step,'benchmark-identities');assert.equal(failure.attempt,'programming-error');
  assert.equal(existsSync(marker),false);writeFileSync(entry,original);

  // A count driver change on the candidate with an acceptance left at accepted
  // main's driver identity is red here, before landing; retired, green; a later approval at the new identity stays.
  const tools={clang:'clang version fixture',perf:'perf version fixture'},hostBin=join(root,'host-bin');mkdirSync(hostBin);
  for(const [name,version] of Object.entries(tools))writeFileSync(join(hostBin,name),`#!${process.execPath}\nif(process.argv[2]!=='--version'){require('node:fs').writeFileSync(${JSON.stringify(marker)},'started');process.exit(97);}\nconsole.log(${JSON.stringify(version)});\n`,{mode:0o755});
  for(const name of ['nts','cc','clang++','git'])symlinkSync(join(bin,name),join(hostBin,name));
  const hostEnv=fixtureEnvironment(t,{NTS_BIN:undefined,PATH:hostBin,TMPDIR:scratch});
  const {countDriverIdentity}=await import('./count-driver-identity.ts');
  const mainDriver=countDriverIdentity(root,git('rev-parse','HEAD'),tools);
  git('checkout','--quiet','-b','candidate');
  write('tooling/bench/src/main.rs',readFileSync(join(root,'tooling/bench/src/main.rs'),'utf8')+'// a count driver change\n');
  git('add','tooling/bench/src/main.rs');git('commit','--quiet','-m','change the count driver');
  const candidateDriver=countDriverIdentity(root,git('rev-parse','HEAD'),tools);assert.notEqual(mainDriver,candidateDriver);
  const acceptancesFile=join(root,'tooling/records/native-count-acceptances.json'),policy=readFileSync(acceptancesFile);
  const row=(driver:string,path:string)=>({path,backend:'c',instructions:100,reps:1,source:'a'.repeat(64),driver,commit:'b'.repeat(40),
    evidence:'~/.cache/nts-scratch/1/count.log',sha256:'c'.repeat(64),decision:'fixture decision',issue:1});
  const acceptances=(...rows:object[])=>writeFileSync(acceptancesFile,JSON.stringify({version:1,acceptances:rows},null,2)+'\n');
  const check=()=>spawnSync(process.execPath,['tooling/bench/build-records.ts','--check-identities','--output',records],{cwd:root,env:hostEnv,encoding:'utf8'});
  acceptances(row(mainDriver,'benchmarks/cases/control'),row('e'.repeat(64),'benchmarks/cases/subject'));
  const stale=check();assert.equal(stale.status,1,stale.stdout+stale.stderr);
  assert.match(stale.stderr,new RegExp(`count acceptance benchmarks/cases/control \\(c\\), approval #1 \\(fixture decision\\).* names the count driver ${mainDriver.slice(0,12)} this change replaces with ${candidateDriver.slice(0,12)}`));
  assert.ok(!stale.stderr.includes('benchmarks/cases/subject (c)'),'an acceptance at another identity is the full check\'s to judge');
  for(const rows of [[row(candidateDriver,'benchmarks/cases/control'),row('e'.repeat(64),'benchmarks/cases/subject')],[row('e'.repeat(64),'benchmarks/cases/subject')]]){
    acceptances(...rows);const result=check();assert.equal(result.status,0,result.stdout+result.stderr);
  }
  writeFileSync(acceptancesFile,policy);
  assert.equal(existsSync(marker),false,'the driver check runs only the host tools\' version queries');
  git('checkout','--quiet','main');assert.equal(check().status,0,'accepted main against itself');

  // The driver change lands, then a later approval names its identity. The
  // full check's revert of it strands that row: it passes and names the row,
  // which the full check's native counts judge. The same diff without the
  // controller's trailers, or a forged claim whose tree is not main with the
  // culprit reversed, is an ordinary change and is refused.
  const culprit=git('rev-parse','candidate');git('merge','--quiet','--ff-only','candidate');
  acceptances(row(candidateDriver,'benchmarks/cases/control'));git('add','tooling/records/native-count-acceptances.json');git('commit','--quiet','-m','approve a rise at the new driver');
  const reversed=git('merge-tree','--write-tree','--no-messages',`--merge-base=${culprit}`,'main',`${culprit}^1`).split('\n')[0]!;
  const revert=(tree:string,...paragraphs:string[])=>git('commit-tree',tree,'-p','main',...paragraphs.flatMap(text=>['-m',text]));
  const subject='Revert "change the count driver"',reverts=`This reverts commit ${culprit}.`,trailers='Full-check-step: tooling\nFull-check-run: /runs/core-fixture';
  const owned=revert(reversed,subject,reverts,trailers);
  git('branch','verified',`${culprit}^1`);
  git('checkout','--quiet','--detach',owned);
  const verified=git('rev-parse','verified');
  const {layout}=await import('../full-check/layout.ts');
  const {COUNT_BACKENDS,compareCounts,writeSnapshots}=await import('../records/native-counts.ts');
  const {counts}=layout(join(hostEnv.HOME!,'.cache'));
  const seed=(drivers:readonly string[])=>{
    const path='benchmarks/cases/control';
    const comparisons=COUNT_BACKENDS.map((backend,index)=>{
      const driver=drivers[index];
      return compareCounts({backend,base:null,revision:verified,band:1,
        identities:new Map(driver === undefined ? [] : [[path,{source:'a'.repeat(64),driver}]]),
        observations:new Map([[path,{kind:'counted',instructions:1000,reps:10}]])});
    });
    return writeSnapshots(counts,comparisons.map(one=>one.snapshot),{version:1,revision:verified,base:null,verdict:'pass',
      backends:comparisons.map(({snapshot,...comparison})=>comparison),walls:{}});
  };
  const stranded=()=>{
    const result=check();assert.equal(result.status,0,result.stdout+result.stderr);
    assert.match(result.stdout,new RegExp(`count acceptance benchmarks/cases/control \\(c\\), approval #1 \\(fixture decision\\).* stays at the count driver ${candidateDriver.slice(0,12)} this full-check revert of ${culprit.slice(0,12)} replaces with ${mainDriver.slice(0,12)}; native counts stay red on it until ${culprit.slice(0,12)}'s reopened task does what it owes: `));
    return result.stdout;
  };
  // The same listing and revert have different remedies depending on the recorded tools.
  const olderDriver=countDriverIdentity(root,verified,{...tools,clang:'clang version older fixture'});
  seed([mainDriver,mainDriver]);
  assert.match(stranded(),new RegExp(`re-base it to ${mainDriver} with a fresh count at that driver`));
  seed([olderDriver,olderDriver]);
  assert.match(stranded(),new RegExp(`re-base it to ${mainDriver} with fresh counts of verified and the candidate: verified ${verified}'s snapshot records driver ${olderDriver.slice(0,12)}, so comparable rows are recounted at the new driver`));
  const mixed=seed([mainDriver,olderDriver]);
  const conditional=`retire it if the rise is gone, or re-base it to ${mainDriver} with fresh counts of verified and the candidate`;
  const reportsMixed=stranded();
  assert.ok(reportsMixed.includes(conditional));
  assert.ok(reportsMixed.includes(`verified ${verified}'s snapshot rows record multiple drivers: ${[mainDriver,olderDriver].sort().join(', ')}`));
  const malformed=join(mixed,'c.tsv');
  writeFileSync(malformed,readFileSync(malformed,'utf8').replace(`"driver":"${mainDriver}",`,''));
  const reportsMalformed=stranded();
  assert.ok(reportsMalformed.includes(conditional));
  assert.ok(reportsMalformed.includes(`verified ${verified}'s count base cannot be read: native counts: benchmarks/cases/control has fields`));
  const empty=seed([]);
  assert.ok(stranded().includes(`re-base it to ${mainDriver} with a fresh count at that driver (listing fallback: verified ${verified} has no snapshot rows`));
  rmSync(join(empty,'c.tsv'));
  const reportsMissing=stranded();
  assert.ok(reportsMissing.includes(conditional));
  assert.ok(reportsMissing.includes(`verified ${verified}'s count base cannot be read:`));
  git('checkout','--quiet','--detach',revert(reversed,subject,reverts));
  const untrailed=check();assert.equal(untrailed.status,1,untrailed.stdout+untrailed.stderr);
  assert.match(untrailed.stderr,new RegExp(`count acceptance benchmarks/cases/control \\(c\\).* names the count driver ${candidateDriver.slice(0,12)} this change replaces`));
  git('checkout','--quiet','--detach',owned);
  write('tooling/bench/src/main.rs',readFileSync(join(root,'tooling/bench/src/main.rs'),'utf8')+'// not the reversed culprit\n');
  git('add','tooling/bench/src/main.rs');git('commit','--quiet','-m',subject,'-m',reverts,'-m',trailers);
  const forged=check();assert.equal(forged.status,1,forged.stdout+forged.stderr);
  assert.match(forged.stderr,new RegExp(`claims to be a full-check culprit revert of ${culprit.slice(0,12)}, but its tree is not accepted main [0-9a-f]{12} with that commit's diff reversed; it is judged as an ordinary change`));
  assert.match(forged.stderr,/count acceptance benchmarks\/cases\/control \(c\).* names the count driver/);
  // A near miss outside the driver's paths: the reversed culprit with one
  // extra hunk elsewhere is not the controller's revert either.
  git('checkout','--quiet','--detach',owned);
  write('notes.md','one extra hunk beside the reversed culprit\n');
  git('add','notes.md');git('commit','--quiet','-m',subject,'-m',reverts,'-m',trailers);
  const nearMiss=check();assert.equal(nearMiss.status,1,nearMiss.stdout+nearMiss.stderr);
  assert.match(nearMiss.stderr,new RegExp(`claims to be a full-check culprit revert of ${culprit.slice(0,12)}, but its tree is not accepted main [0-9a-f]{12} with that commit's diff reversed; it is judged as an ordinary change`));
  assert.match(nearMiss.stderr,/count acceptance benchmarks\/cases\/control \(c\).* names the count driver/);
  assert.equal(existsSync(marker),false,'the culprit route runs no tool beyond the version queries');
  git('checkout','--quiet','candidate');git('branch','-D','main');const gone=check();assert.equal(gone.status,1);assert.match(gone.stderr,/count acceptances: accepted main is unavailable/);
});


test('benchmark member declaration matches the build projects and retains compiled assets',async t=>{
  const {moduleGraph}=await import('../gate/module-closure.ts');
  const {projectMembers,executableModuleSource}=await import('../gate/reader-inputs/main.ts');
  const {projectInputOwner}=await import('../gate/project-inputs.ts');
  const {prepareGeneratedProject}=await import('../gate/generated-project.ts');
  const {projectFor}=await import('./compile-producer.ts');
  const {API}=await import('typescript/sync');
  const {pathToFileURL}=await import('node:url');
  const {relative}=await import('node:path');
  const root=testScratch(t,'benchmark-member-projects'),scratch=join(root,'scratch');mkdirSync(scratch);
  const put=(path:string,text:string)=>{mkdirSync(join(root,path,'..'),{recursive:true});writeFileSync(join(root,path),text);};
  put('package.json','{"type":"module"}');
  put('tsconfig.fixtures.json','{"compilerOptions":{"types":[],"noLib":true,"module":"esnext","moduleResolution":"bundler","target":"es2022"}}');
  for(const name of ['default','own']){
    put(`benchmarks/cases/${name}/case.ts`,"import {value} from './dependency.js';export const answer=value;export const data=new URL('./data.txt',import.meta.url);");
    put(`benchmarks/cases/${name}/dependency.ts`,'export const value=1;');
    put(`benchmarks/cases/${name}/unimported.ts`,'export const other=2;');
    put(`benchmarks/cases/${name}/data.txt`,'runtime bytes');
  }
  put('benchmarks/cases/own/tsconfig.json','{"compilerOptions":{"types":[],"noLib":true,"module":"esnext","moduleResolution":"bundler","target":"es2020"},"files":["case.ts"]}');
  put('benchmarks/cases/not-a-case/ignored.ts','export {};');
  const entry=projectMembers(pathToFileURL(join(root,'benchmarks/cases/')),'','compiled-program',{member:'case.ts',defaultConfig:'../../tsconfig.fixtures.json',include:'directory'});
  const graph=moduleGraph({sourceRoot:root,generatedTemporaryParent:join(scratch,'graph')}),owner=projectInputOwner(root),api=new API({cwd:root});
  try{
    const actual=graph.describe([entry]),expectedModules=new Set<string>();
    for(const name of ['default','own']){
      const directory=`benchmarks/cases/${name}`,config=projectFor(root,directory,scratch);
      const real=owner.read([{kind:'config',path:relative(root,config)}]);
      for(const file of real.modules)expectedModules.add(file.path);
      const prepared=name==='default'?prepareGeneratedProject({source:root,extends:'tsconfig.fixtures.json',directory,include:'directory',parent:join(scratch,'comparison')}):undefined;
      try{
        const original=api.parseConfigFile(config),declared=api.parseConfigFile(prepared?.config??config);
        const options=(value:typeof original)=>{const result={...value.options};delete result.configFilePath;return result;};
        assert.deepEqual(declared.fileNames,original.fileNames,'actual compile-producer roots');
        assert.deepEqual(options(declared),options(original),'actual compile-producer options');
      }finally{prepared?.close();}
      assert.ok(actual.moduleFiles.includes(directory+'/dependency.ts'),'.js resolves through the Program to .ts');
      assert.ok(actual.files.includes(directory+'/data.txt'),'compiled-program assets stay obligations');
    }
    assert.deepEqual(actual.moduleFiles.filter(executableModuleSource),[...expectedModules].sort(),'the declared executable source set equals actual Program sources');
    assert.ok(actual.moduleFiles.includes('benchmarks/cases/default/unimported.ts'));
    assert.ok(!actual.moduleFiles.includes('benchmarks/cases/own/unimported.ts'),'own config wins over directory default');
    assert.ok(!actual.files.includes('benchmarks/cases/not-a-case/ignored.ts'));
    assert.ok(actual.optionalFiles.some(row=>row.path==='benchmarks/cases/default/tsconfig.json'&&!row.present));
    assert.ok(actual.optionalFiles.some(row=>row.path==='benchmarks/cases/not-a-case/case.ts'&&!row.present));
  }finally{graph.close();owner.close();api.close();}
});
