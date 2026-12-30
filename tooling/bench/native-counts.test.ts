import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, readdirSync, renameSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";
import { testScratch } from "../gate/test-scratch.ts";
import { testEnvironment } from "../gate/test-environment.ts";
import { gitArguments } from "../gate/git-arguments/main.ts";
import { completedStep, ToolingInstrumentError } from "../gate/step-result.ts";
import { acceptsLegacyNativeCountsSkip, LEGACY_NATIVE_COUNTS_SKIP } from "../gate/verdict-policy.ts";
import { spawnTest } from "../gate/test-wait.ts";
import { scratchRepo } from "../landing/scratch-repo.ts";
import { COUNT_DRIVER_ENTRY, countProbeLauncher } from "./count-probe-launcher.ts";
import { COUNT_BACKENDS, compareCounts, verdictOf, writeSnapshots, type CountSnapshot } from "../records/native-counts.ts";
import { cachedRecount, checkProbeBase, chosenBase, comparisonLines, countReplayRequests, countRow, readBands, readBase, recountBase, requireProbeDriver, rowObservations } from "./native-counts.ts";
import { COUNT_DRIVER_REPLAY_COMPATIBILITY, compatibleCountDriverTree, countDriverIdentity } from "./count-driver-identity.ts";
import { digestOf, sourceDigest } from "./source-identity.ts";

const DIGEST = "d".repeat(64);
const header = (digest = DIGEST) => JSON.stringify({ version: 1, status: "header", source_digest: digest });
const lines = (...rows: unknown[]) => [header(), ...rows.map(row => JSON.stringify(row))].join("\n") + "\n";

test("replay preserves the old measurement identity for exactly its approved driver blob", () => {
  const { previous, replay } = COUNT_DRIVER_REPLAY_COMPATIBILITY;
  assert.notEqual(previous, replay);
  const entry = (blob: string, path = "tooling/bench/count-driver.ts") => `100644 blob ${blob}\t${path}\n`;
  const unrelated = entry(replay, "benchmarks/common/main.cpp");
  assert.equal(compatibleCountDriverTree(entry(replay) + unrelated), entry(previous) + unrelated);
  const later = entry(replay.replace(/^./, c => c === "0" ? "1" : "0"));
  assert.equal(compatibleCountDriverTree(later + unrelated), later + unrelated);
  assert.equal(compatibleCountDriverTree(entry(previous)), entry(previous));
});

test("replay requests only the comparable case and backend cells", () => {
  const event = "benchmarks/cases/event-state", other = "benchmarks/cases/changed", fresh = "benchmarks/cases/new";
  const commit = "a".repeat(40), source = "b".repeat(64), driver = "c".repeat(64);
  const identity = { source, driver };
  const cell = (path: string, reps: number, patch = {}) => ({ path, value: { ...identity, commit, instructions: 100_000_000, reps, ...patch } });
  const snapshots = new Map(COUNT_BACKENDS.map((backend): [typeof backend, CountSnapshot] => [backend, {
    metadata: { version: 1, revision: commit, backend },
    rows: backend === "c" ? [cell(event, 60167), cell(other, 89, { source: "d".repeat(64) })] : [cell(event, 63107)],
  }]));
  const identities = new Map([[event, identity], [other, identity], [fresh, identity]]);
  requireProbeDriver(snapshots, identities, driver);
  const foreign = "e".repeat(64);
  assert.throws(() => requireProbeDriver(snapshots, identities, foreign), new RegExp(`probe driver ${foreign} differs from accepted base driver ${driver}`));
  const changedSource = new Map([[event, { source: "f".repeat(64), driver: foreign }]]);
  assert.throws(() => requireProbeDriver(snapshots, changedSource, foreign), new RegExp(`probe driver ${foreign} differs from accepted base driver ${driver}`));
  assert.deepEqual([...countReplayRequests(identities, snapshots)], [[event, '{"event-state.nts":60167,"event-state.ntsllvm":63107}']]);
  assert.deepEqual([...countReplayRequests(identities)], []);
  snapshots.get("c")!.rows.push(cell(event, 2));
  assert.throws(() => countReplayRequests(identities, snapshots), /duplicate replay for benchmarks\/cases\/event-state \(nts C\)/);
  snapshots.get("c")!.rows = [cell(event, 1.5)];
  assert.throws(() => countReplayRequests(identities, snapshots), /benchmarks\/cases\/event-state \(nts C\) repetitions must be a whole number/);
});

test("a changed count driver compares against verified under that driver, including a planted rise", async t => {
  const directory = testScratch(t, "native-recount");
  const unchanged = "benchmarks/cases/same", changed = "benchmarks/cases/changed", editedSource = "benchmarks/cases/edited-source";
  const revision = "a".repeat(40), candidate = "b".repeat(40);
  const source = "c".repeat(64), oldDriver = "d".repeat(64), driver = "e".repeat(64);
  const paths = [unchanged, changed, editedSource];
  const identities = new Map(paths.map(path => [path, { source: path === editedSource ? DIGEST : source, driver }]));
  const snapshots = new Map(COUNT_BACKENDS.map((backend): [typeof backend, CountSnapshot] => [backend, {
    metadata: { version: 1, backend, revision },
    rows: paths.map(path => ({ path, value: { source, driver: oldDriver, commit: revision, instructions: 12, reps: 4 } })),
  }]));
  const plan = { base: { revision, snapshots, verdict: null, fingerprint: "f".repeat(64), walls: {}, streaks: { c: {}, llvm: {} } },
    identities, directory, driver, paths, cache: true };
  const bench = join(directory, "stub-bench");
  // The new instrument counts 10 instructions/op instead of the accepted
  // driver's 3. Planted growth in one cell is independent of that change.
  writeFileSync(bench, `#!/bin/sh
[ "$5" = "$FIXTURE_BUILD_OUTPUT/build/$8" ] || exit 2
row="$8"
printf '%s\\n' '${header()}' "{\\"row\\":\\"$row\\",\\"status\\":\\"counted\\",\\"cells\\":{\\"nts C\\":{\\"instructions\\":40,\\"reps\\":4},\\"nts LLVM\\":{\\"instructions\\":40,\\"reps\\":4}}}" > "$7"
`, { mode: 0o700 });
  const calls: string[] = [];
  const measure = (path: string) => {
    calls.push(path);
    return countRow(bench, path, join(directory, "verified"), DIGEST, testEnvironment({ FIXTURE_BUILD_OUTPUT: directory }),
      () => 0, undefined, "", { root: directory, commit: revision, buildOutput: directory });
  };
  const base = await recountBase(plan, cachedRecount(plan), 1, measure);
  assert.deepEqual(calls, [unchanged, changed]);
  assert.equal(base.get("c")!.rows.find(row => row.path === editedSource)!.value.driver, oldDriver);
  assert.deepEqual(base.get("llvm")!.rows.find(row => row.path === unchanged)!.value,
    { source, driver, commit: revision, instructions: 40, reps: 4 });
  const compare = (rise: boolean) => COUNT_BACKENDS.map(backend => {
    const observations = new Map(paths.map(path => [path, {
      kind: "counted" as const, instructions: rise && path === changed && backend === "c" ? 60 : 40, reps: 4,
    }]));
    return compareCounts({ backend, base: base.get(backend)!, revision: candidate, identities, observations, repeats: observations, band: 100 });
  });
  assert.equal(verdictOf(compare(false)), "pass");
  assert.equal(verdictOf(compare(true)), "fail");
  assert.deepEqual(compare(true).flatMap(one => one.rose.map(row => row.path)), [changed]);
  assert.match(comparisonLines(compare(true)[0]!).join("\n"), /ROSE past its band: benchmarks\/cases\/changed/);
  assert.deepEqual(await recountBase(plan, cachedRecount(plan), 1, async () => assert.fail("the verified count is cached")), base);
  await assert.rejects(recountBase({ ...plan, cache: false }, { store: directory, cached: undefined }, 1,
    async path => ({ path, wall_s: 0, observations: new Map() })), /cannot recount verified.*nts C benchmarks\/cases\/same/);
});

test("a probe reports the dropped LLVM approval before an incompatible C base driver can hold it", () => {
  const path = "benchmarks/cases/awfy-towers", commit = "a".repeat(40);
  const source = "b".repeat(64), driver = "c".repeat(64), incompatible = "d".repeat(64);
  const snapshots = new Map(COUNT_BACKENDS.map((backend): [typeof backend, CountSnapshot] => [backend, {
    metadata: { version: 1, revision: commit, backend },
    rows: [{ path, value: { source, driver, commit, instructions: 653_277, reps: 1 } }],
  }]));
  const base = { revision: commit, verdict: null, snapshots };
  const identities = new Map([[path, { source, driver: incompatible }]]);
  const comparisons = checkProbeBase(commit, base, identities, incompatible, [{
    path, backend: "llvm", source, driver, commit, evidence: "~/.cache/nts-scratch/1337/core.log",
    sha256: "e".repeat(64), instructions: 657_380, reps: 1, decision: "towers decision", issue: 1337,
  }]);
  assert.equal(verdictOf(comparisons), "fail");
  assert.equal(comparisons.flatMap(comparisonLines).filter(line => line.includes("dropped approval")).length, 1);
  assert.match(comparisonLines(comparisons[1]!).join("\n"), /nts LLVM dropped approval: benchmarks\/cases\/awfy-towers: approval #1337 .*driver identity changed/);
  assert.throws(() => checkProbeBase(commit, base, identities, incompatible, []), /probe driver .*differs from accepted base driver/);
});

test("the historical adapter redirects only its exact executable entry and keeps the candidate's root and imports", async t => {
  const repo = scratchRepo(t, "native-counts-launcher");
  const env = { ...repo.env, PATH: dirname(process.execPath) + ":" + repo.env.PATH };
  const commit = repo.commit({
    [COUNT_DRIVER_ENTRY]: 'export const countDriver = "candidate";\n',
    "tooling/bench/host-columns.ts": `import { countDriver } from "./count-driver.ts";
process.stdout.write(JSON.stringify({ countDriver, cwd: process.cwd(), path: process.env.PATH }) + "\\n");
`,
  }, "historical bench tooling");
  const candidateBlob = repo.git(["rev-parse", `HEAD:${COUNT_DRIVER_ENTRY}`]);
  const driver = join(repo.dir, "controller-driver.mjs");
  writeFileSync(driver, `process.stdout.write(JSON.stringify({ args: process.argv.slice(1), cwd: process.cwd(), path: process.env.PATH }) + "\\n");
`);
  const launcher = countProbeLauncher(repo.root, candidateBlob, driver, env, repo.dir);
  const path = "benchmarks/cases/event-state", bench = join(repo.dir, "bench");
  const makeBench = (command: string) => writeFileSync(bench, `#!/bin/sh
set -eu
[ "$2" = "$PWD" ] && [ "$3" = --count ]
node "$PWD/tooling/bench/host-columns.ts"
${command}
printf '%s\\n' '${header()}' '{"row":"event-state","status":"counted","cells":{"nts C":{"instructions":12,"reps":1},"nts LLVM":{"absent":"test arm"}}}' > "$7"
`, { mode: 0o700 });
  try {
    const count = (arm: string) => countRow(bench, path, join(repo.dir, arm), DIGEST, env, () => 0, undefined, "", { root: repo.root, commit, launcher });
    makeBench('node "$PWD/tooling/bench/count-driver.ts" 0 "$5/count/native" -- "$5/event-state.nts"');
    assert.equal((await count("direct")).observations.get("c")?.kind, "counted");
    const row = JSON.parse(readFileSync(join(repo.dir, "direct/rows/event-state.log"), "utf8"));
    const build = join(repo.dir, "direct/build/event-state");
    assert.deepEqual(JSON.parse(row.output[0]), { countDriver: "candidate", cwd: repo.root, path: env.PATH });
    assert.deepEqual(JSON.parse(row.output[1]), {
      args: [driver, "0", join(build, "count/native"), "--", join(build, "event-state.nts")], cwd: repo.root, path: env.PATH,
    });
    assert.equal(launcher.redirects(), 1);
    for (const [arm, command] of [
      ["alias", 'node "$PWD/tooling/bench/./count-driver.ts" 0 "$5/count/native" -- "$5/event-state.nts"'],
      ["omitted", ""],
    ]) {
      makeBench(command!);
      await assert.rejects(count(arm!), /count without a controller driver redirect/);
    }
    assert.equal(repo.git(["status", "--porcelain"]), "");
    const entry = join(repo.root, COUNT_DRIVER_ENTRY), redirect = launcher.row();
    writeFileSync(entry, "export const countDriver = 'different';\n");
    const mismatch = spawnTest("node", [entry, "0", build, "--", "event-state.nts"],
      { cwd: repo.root, env: { ...env, ...redirect.env }, encoding: "utf8" });
    assert.equal(mismatch.status, 3);
    assert.ok(mismatch.stderr.includes(entry) && mismatch.stderr.includes(`expected ${candidateBlob}`));
    assert.deepEqual(redirect.redirected(), []);
  } finally { launcher.close(); }
  assert.ok(readdirSync(repo.dir).every(name => !name.startsWith("nts-count-probe-")));
});

test("a native count digest hold names paths present only in the checkout or commit", async t => {
  const repo = scratchRepo(t, "native-counts-source-paths");
  const source = "runtime/opening-handshake/003.html", renamed = "runtime/opening-hafdshake/003.html";
  const content = "source bytes\n";
  const commit = repo.commit({ [source]: content, "tooling/cli/source-roots.txt": "nts-bench: runtime\n" }, "count sources");
  const expected = sourceDigest(repo.root, commit, "nts-bench");
  const embedded = digestOf([{ path: renamed, content: Buffer.from(content) }]);
  const bench = join(repo.dir, "nts-bench");
  writeFileSync(bench, `#!/bin/sh
printf '%s\\n' '${header(embedded)}' > "$7"
`, { mode: 0o700 });
  const count = () => countRow(bench, "benchmarks/cases/fib", join(repo.dir, "out"), expected, repo.env,
    () => 0, undefined, "", { root: repo.root, commit });
  const at = (path: string) => join(repo.root, path);
  mkdirSync(dirname(at(renamed)));
  renameSync(at(source), at(renamed));
  await assert.rejects(count(), (error: unknown) => error instanceof ToolingInstrumentError && error.kind === "tooling-setup"
    && error.message.includes(`digest ${embedded.slice(0, 12)}, expected ${expected.slice(0, 12)}`)
    && error.message.includes(`only in the current checkout: ["${renamed}"]`)
    && error.message.includes(`only in the commit: ["${source}"]`));

  renameSync(at(renamed), at(source));
  await assert.rejects(count(), (error: unknown) => error instanceof ToolingInstrumentError && error.kind === "tooling-setup"
    && error.message.includes("only in the current checkout: []. Source paths only in the commit: []."));
});

test("a probe's driver identity uses the actual controller blob and the candidate harness", t => {
  const repo = scratchRepo(t, "native-counts-driver");
  const candidate = repo.commit({ [COUNT_DRIVER_ENTRY]: "candidate\n", "benchmarks/common/main.cpp": "adapter\n" }, "candidate");
  const controller = repo.commit({ [COUNT_DRIVER_ENTRY]: "controller\n" }, "controller");
  const tools = { clang: "clang", perf: "perf" };
  const blob = repo.git(["rev-parse", `${controller}:${COUNT_DRIVER_ENTRY}`]);
  assert.equal(countDriverIdentity(repo.root, candidate, tools, blob), countDriverIdentity(repo.root, controller, tools));
  assert.notEqual(countDriverIdentity(repo.root, candidate, tools, blob), countDriverIdentity(repo.root, candidate, tools));
});

test("a row's structured counts become one observation per backend", () => {
  const counted = rowObservations(lines({ version: 1, row: "fib", status: "counted", cells: {
    "nts C": { instructions: 101_699_726, reps: 16 }, "nts LLVM": { absent: "refused" }, "C++": { absent: "not counted" } } }), "fib", DIGEST);
  assert.deepEqual(counted.get("c"), { kind: "counted", instructions: 101_699_726, reps: 16 });
  assert.deepEqual(counted.get("llvm"), { kind: "absent", reason: "refused" });
  // A count marked unsettled beside a settled one is never a base or head; the settled one is.
  const marked = rowObservations(lines({ version: 1, row: "fib", status: "counted", cells: {
    "nts C": { instructions: 101_699_726, reps: 16 }, "nts LLVM": { instructions: 101_699_726, reps: 16,
      unsettled: { warmup: 16, reach: 20_000, work_1_per_op: 6_356_232.9, work_2_per_op: 8_263_102.8, ratio: 1.3, reference: 1 } } } }), "fib", DIGEST);
  assert.deepEqual(marked.get("c"), { kind: "counted", instructions: 101_699_726, reps: 16 });
  assert.deepEqual(marked.get("llvm"), { kind: "absent", reason: "unsettled at warmup 16: an unsettled count is never a base or head" });
  for (const stage of ["row", "instrument"] as const) {
    const failed = rowObservations(lines({ version: 1, row: "fib", status: "failed", stage, reason: "why" }), "fib", DIGEST);
    assert.deepEqual([...failed.values()], COUNT_BACKENDS.map(() => ({ kind: "failed", stage, reason: "why" })));
  }
  assert.equal(rowObservations(lines({ version: 1, row: "launch-x", status: "launch" }), "launch-x", DIGEST).get("c")!.kind, "launch");
  // A reason is its first line: a compiler's whole diagnostic stays in the row's log.
  assert.deepEqual(rowObservations(lines({ version: 1, row: "fib", status: "failed", stage: "row", reason: "\nclang: error: x\n  389 | static ...\n" }), "fib", DIGEST).get("c"),
    { kind: "failed", stage: "row", reason: "clang: error: x" });
  // A run that stopped after its header names no result: the instrument's.
  assert.equal(rowObservations(lines(), "fib", DIGEST).get("llvm")!.kind, "missing");
});

test("counts from a binary built from other sources, or malformed, are refused", () => {
  assert.throws(() => rowObservations([header("e".repeat(64)), ""].join("\n"), "fib", DIGEST),
    (error: unknown) => error instanceof ToolingInstrumentError && /built from sources other than this commit's/.test(error.message));
  assert.throws(() => rowObservations(lines({ version: 1, row: "fib", status: "counted", cells: { "nts C": { instructions: 0, reps: 1 }, "nts LLVM": { absent: "x" } } }), "fib", DIGEST), /malformed nts C count/);
  assert.throws(() => rowObservations(lines({ version: 1, row: "fib", status: "counted", cells: {} }), "fib", DIGEST), /no nts C cell/);
  assert.throws(() => rowObservations("", "fib", DIGEST), /wrote no header/);
});

test("an old controller's count step is visibly skipped and leaves no output, even with a stray seed", t => {
  const entry = fileURLToPath(new URL("./native-counts.ts", import.meta.url));
  const output = join(testScratch(t, "native-counts-skipped"), "output");
  for (const base of [undefined, "seed"]) {
    const env = testEnvironment({ NTS_COUNT_BASE: base });
    const run = spawnTest(process.execPath, [entry, "--output", output], { env, encoding: "utf8" });
    assert.equal(run.status, 77, run.stdout + run.stderr);
    const step = completedStep(run.status, run.signal, run.stdout + run.stderr);
    assert.deepEqual(step, { verdict: "SKIPPED", reason: "not measured: the full check at verified predates native counts" });
    assert.equal(acceptsLegacyNativeCountsSkip("native-counts", step.reason, env), true);
    assert.equal(existsSync(output), false);
  }
  assert.equal(acceptsLegacyNativeCountsSkip("native-counts", "counter unavailable", {}), false);
  assert.equal(acceptsLegacyNativeCountsSkip("on-device", LEGACY_NATIVE_COUNTS_SKIP, {}), false);
  assert.equal(acceptsLegacyNativeCountsSkip("native-counts", LEGACY_NATIVE_COUNTS_SKIP, { NTS_COUNT_PROTOCOL: "1" }), false);
});

test("a current controller missing its base holds by name", () => {
  assert.throws(() => chosenBase(undefined, { NTS_COUNT_PROTOCOL: "1" }),
    (error: unknown) => error instanceof ToolingInstrumentError && /no base supplied \(NTS_COUNT_BASE\)/.test(error.message));
  assert.throws(() => chosenBase(undefined, { NTS_COUNT_PROTOCOL: "2", NTS_COUNT_BASE: "seed" }),
    (error: unknown) => error instanceof ToolingInstrumentError && /unsupported NTS_COUNT_PROTOCOL/.test(error.message));
});

test("a current controller supplies a comparison base or an explicit seed", () => {
  const env = { NTS_COUNT_PROTOCOL: "1" };
  assert.equal(chosenBase(undefined, { ...env, NTS_COUNT_BASE: "seed" }), "seed");
  assert.equal(chosenBase(undefined, { ...env, NTS_COUNT_BASE: "/store/base" }), "/store/base");
  assert.equal(chosenBase("/store/override", { ...env, NTS_COUNT_BASE: "seed" }), "/store/override");
});

test("an operator's explicit seed or comparison base needs no controller protocol", () => {
  assert.equal(chosenBase("seed", {}), "seed");
  assert.equal(chosenBase("/store/base", {}), "/store/base");
  assert.equal(chosenBase("/store/base", { NTS_COUNT_PROTOCOL: "2", NTS_COUNT_BASE: "seed" }), "/store/base");
});

test("a base that names another revision, or holds a row measured off its history, is refused", t => {
  const root = testScratch(t, "native-counts-base"), env = testEnvironment();
  const git = (...args: string[]) => execFileSync("git", gitArguments(args), { cwd: root, env, encoding: "utf8" }).trim();
  git("init", "-q"); git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "one");
  const one = git("rev-parse", "HEAD");
  git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "two");
  const two = git("rev-parse", "HEAD");
  const store = join(root, "store"), row = (commit: string) => ({ path: "benchmarks/cases/fib", value: { source: "1".repeat(64), driver: "2".repeat(64), commit, instructions: 10, reps: 1 } });
  const write = (revision: string, measured: string) => writeSnapshots(store, COUNT_BACKENDS.map(backend => ({ metadata: { version: 1, backend, revision }, rows: [row(measured)] })),
    { version: 1, revision, base: null, verdict: "pass", backends: [], walls: { "benchmarks/cases/fib": 7 } });
  // A row measured at an ancestor of the base is its history.
  assert.deepEqual(readBase(write(two, one), root).walls, { "benchmarks/cases/fib": 7 });
  const expected = readBase(join(store, two), root).fingerprint;
  write(two, two);
  const replacement = readBase(join(store, two), root).fingerprint;
  assert.notEqual(expected, replacement);
  assert.throws(() => readBase(join(store, two), root, expected), new RegExp(`snapshot digest ${replacement}, expected ${expected}`));
  // A row measured at a descendant is not.
  assert.throws(() => readBase(write(one, two), root), /holds a row measured at .* which is not in its history/);
  // A snapshot whose name and contents disagree is a stale-commit base.
  renameSync(join(store, one), join(store, "f".repeat(40)));
  assert.throws(() => readBase(join(store, "f".repeat(40)), root), (error: unknown) => error instanceof ToolingInstrumentError && /cannot be read: .*was accepted at/.test(error.message));
  assert.throws(() => readBase(join(store, "0".repeat(40)), root), /cannot be read: .*c\.tsv is missing.*never a neighbour/);
});

test("the bands are count-bands.json's for each backend's column, and each kind of row has its line", () => {
  assert.deepEqual(readBands(JSON.stringify({ columns: [{ name: "nts C", band_basis_points: 1 }, { name: "nts LLVM", band_basis_points: 2 }] })), { c: 1, llvm: 2 });
  assert.throws(() => readBands(JSON.stringify({ columns: [{ name: "nts C", band_basis_points: 1 }] })), /no band for nts LLVM/);
  assert.deepEqual(comparisonLines({ backend: "llvm", rose: [{ path: "p", text: "1 -> 2" }], lost: [], held: [], dropped: [], pending: [{ path: "q", text: "new" }], invalidated: [], gone: [], unmeasured: [], unsteady: [], stuck: [], streaks: {}, kept: 0,
    acceptedRises: [{ path: "r", text: "approved" }], absorbedAcceptances: [{ path: "s", text: "removable" }],
    droppedAcceptances: [{ path: "t", text: "source identity changed", cause: "identity" }], absorbed: [],
    inertAcceptances: [{ path: "u", text: "case not selected" }],
    snapshot: { metadata: { version: 1, backend: "llvm", revision: "a".repeat(40) }, rows: [] } }), [
    "nts LLVM ROSE past its band: p: 1 -> 2", "nts LLVM approved rise, recorded: r: approved",
    "nts LLVM dropped approval: t: source identity changed", "nts LLVM absorbed approval: s: removable",
    "nts LLVM inert approval: u: case not selected", "nts LLVM pending, recorded: q: new",
  ]);
});
