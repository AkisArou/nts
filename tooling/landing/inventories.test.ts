import assert from "node:assert/strict";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { test, type TestContext } from "node:test";
import { collectFullGateCensus, fullGateRetirements, restoreFullGateAllowances, runFullGateCensus } from "../gate/full-gate-census.ts";
import { fullGateFamily } from "../gate/full-gate-record-family.ts";
import { emitInventory, INVENTORY_STEPS, type InventoryPolicy } from "../gate/landing-inventory-output.ts";
import { parseDelta } from "../records/delta.ts";
import { createRecorder } from "../records/recorder-core.ts";
import { fileInput } from "../gate/reader-inputs/main.ts";
import { TYPE_PROJECTS } from "../gate/tooling-type-projects.ts";
import { parseDiagnosticRecord, serializeDiagnosticRecord, TOOLING_PROJECT } from "../gate/tooling-type-records.ts";
import { checkTypeInventory, checkTypeProjects, writeTypeProjectRecord } from "../gate/tooling-types.ts";
import { advanceMain, committedInventory, commitMessage, commitParents, conflictedFiles, INVENTORY_PATHS, landingReplay } from "./git.ts";
import { assertInventoryPublication, keepCheckedDiagnostics, landingInventoryPolicy, observationInventoryPolicy, observedTypes, prepareInventoryPolicy, publishInventories } from "./inventories.ts";
import { Queue } from "./queue.ts";
import type { Ran } from "./run.ts";
import { scratchRepo } from "./scratch-repo.ts";

const fallback = INVENTORY_PATHS["gate-inputs"], diagnostics = INVENTORY_PATHS["tooling-types"];
const a = "unplaced/a.data", b = "unplaced/b.data";
const first = "tooling/a.ts", second = "tooling/b.ts", kept = "tooling/keep.ts";
const marker = "tooling/gate/landing-inventory-output.ts";
const broken = 'export const value: number = "wrong";\n';
const configBase = fileURLToPath(fileInput(new URL("../../tsconfig.base.json", import.meta.url)));

function fallbackRecord(files: string[]): string {
  return JSON.stringify({ version: 2, files, policy: [] }, null, 2) + "\n";
}

function fixture(t: TestContext, writers = true) {
  const repo = scratchRepo(t, "landing-inventories"), git = { root: repo.root, env: repo.env };
  const fullCensus = () => collectFullGateCensus(repo.git(["ls-files", "unplaced"]).split("\n").filter(Boolean),
    () => ({ full: true, reasons: ["fixture has no reader"] }), []);
  const types = () => checkTypeProjects(repo.root, [TYPE_PROJECTS[0]!]);
  repo.commit({
    [a]: "a\n", [b]: "b\n", [first]: broken, [second]: broken, [kept]: "export const kept = 1;\n",
    ...(writers ? { [marker]: "export {};\n" } : {}),
    [TOOLING_PROJECT]: JSON.stringify({ extends: configBase, compilerOptions: {
      rootDir: "..", types: [], allowJs: true, checkJs: true, noCheck: false, composite: false, incremental: false,
      declaration: false, declarationMap: false, emitDeclarationOnly: false, noEmit: true,
    }, include: ["**/*.ts"] }),
    [fallback]: fallbackRecord([a, b]), [diagnostics]: serializeDiagnosticRecord({ version: 2, projects: {} }),
  }, "inventory fixture");
  writeTypeProjectRecord(join(repo.root, diagnostics), types(), { version: 2, projects: {} }, true);
  const seed = readFileSync(join(repo.root, diagnostics), "utf8");
  const base = repo.commit({ [diagnostics]: seed }, "accept fixture allowances");
  const queue = new Queue(join(repo.dir, "queue"));
  const measure = (policy: InventoryPolicy, run: string) => {
    const env = { ...repo.env, NTS_GATE_RUN_DIR: run };
    const type = checkTypeInventory(types(), parseDiagnosticRecord(JSON.parse(policy.baseline["tooling-types"]!)), policy.pendingTypes, policy.observe);
    if (policy.emit && type.body !== undefined) emitInventory("tooling-types", type.body, env);
    return type.problems;
  };
  const start = (from: string, name: string, edits: Parameters<typeof repo.commit>[0], message = name) => {
    repo.git(["switch", "-q", "-c", name, from]);
    return repo.commit(edits, message);
  };
  const check = async (on: string, sha: string, run: string, by = "agent", first = false) => {
    const entry = queue.submit(sha, { by, first });
    const replay = landingReplay(git, on, sha, null, () => {});
    assert.equal(replay.state, "check", JSON.stringify(replay));
    if (replay.state !== "check") throw Error("fixture did not replay");
    const observed: string[] = [];
    const policy = await prepareInventoryPolicy(git, on, entry, async revision => {
      observed.push(revision);
      const history = join(run, revision);
      repo.git(["switch", "-q", "--detach", revision]);
      assert.deepEqual(measure(observationInventoryPolicy(git, revision), history), []);
      assert.equal(repo.git(["status", "--porcelain"]), "");
      return observedTypes(green(history)).body;
    });
    repo.git(["switch", "-q", "--detach", replay.tip]);
    return { problems: measure(policy, run), candidate: replay.tip, observed };
  };
  return { repo, git, types, fullCensus, base, seed, start, check, measure };
}

function green(run: string): Ran {
  return { run, state: "green", message: "green", pending: [], refresh: [], wall_s: 0,
    steps: INVENTORY_STEPS.map(name => ({ name, verdict: "PASS" })) };
}

test("two same-base retirements land and measured retirements survive other records and a later landing", async t => {
  const { repo, git, base, seed, start, check, types, fullCensus } = fixture(t);
  const handRecord = (keep: string) => {
    const row = parseDiagnosticRecord(JSON.parse(seed)).projects[TOOLING_PROJECT]!;
    return JSON.stringify({ version: 2, projects: { [TOOLING_PROJECT]: { ...row, modules: [keep], counts: { [keep]: 1 } } } });
  };
  const one = start(base, "one", { [a]: null, [first]: null, [fallback]: JSON.stringify({ version: 2, files: [b], policy: [] }), [diagnostics]: handRecord(second) });
  const two = start(base, "two", { [b]: null, [second]: null, [fallback]: JSON.stringify({ version: 2, files: [a], policy: [] }), [diagnostics]: handRecord(first) });
  assert.deepEqual(conflictedFiles(git, two, one).sort(), [fallback, diagnostics].sort());
  let main = base;
  for (const [index, submission] of [one, two].entries()) {
    const run = join(repo.dir, "run-" + index), checked = await check(main, submission, run);
    assert.deepEqual(checked.problems, []);
    assert.equal(committedInventory(git, checked.candidate, fallback), committedInventory(git, main, fallback));
    assert.equal(committedInventory(git, checked.candidate, diagnostics), committedInventory(git, main, diagnostics));
    const publication = publishInventories(git, checked.candidate, green(run));
    assert.deepEqual(commitParents(git, publication.tip), [checked.candidate]);
    assert.deepEqual(advanceMain(git, main, publication.tip), { ok: true, via: "refs/heads/main" });
    main = publication.tip;
  }
  repo.git(["switch", "-q", "main"]);
  assert.equal(committedInventory(git, main, fallback), fallbackRecord([a, b]));
  const censusRun = join(repo.dir, "core-run"), deltaFile = join(censusRun, "delta.json");
  runFullGateCensus(repo.root, fullCensus, { output: body => emitInventory("gate-inputs", body, { ...repo.env, NTS_GATE_RUN_DIR: censusRun }) });
  writeFileSync(join(censusRun, "summary.json"), JSON.stringify({ verdict: "green", identities: { commit: main },
    environment: { canonical: true }, steps: [{ name: "gate-inputs", verdict: "PASS" }] }));
  const recorder = createRecorder({ census: { family: fullGateFamily, steps: ["gate-inputs"], part: "core" } }, undefined, { recordingRun: censusRun });
  const accepted = new Map([["census", [{ kind: "census", name: "full-gate inventory", record: fallback }]]]);
  assert.equal(recorder.recordPending(repo.root, ["census"], undefined, () => {}, accepted, deltaFile), 0);
  const delta = parseDelta(readFileSync(deltaFile, "utf8"));
  assert.equal(delta.rows[0]?.after, fallbackRecord([]));
  writeFileSync(join(repo.root, fallback), fallbackRecord([a, b]));
  repo.git(["switch", "-q", "--detach", main]);
  assert.deepEqual(await recorder.applyDelta(repo.root, delta, { say: () => {} }), { applied: 1, already: 0, skipped: 0 });
  const submission = repo.commit({ [fallback]: readFileSync(join(repo.root, fallback), "utf8") }, `record census\n\nRecords-measured-at: ${main}\n`);
  assert.equal(landingReplay(git, main, submission, null, () => {}).state, "withdrawn");
  repo.git(["update-ref", "refs/full-check/records/" + main.slice(0, 12), submission]);
  assert.deepEqual(landingReplay(git, main, submission, null, () => {}), { state: "check", tip: submission });
  const stale = start(main, "moved-source", { "README.md": "changed census input\n" });
  assert.deepEqual(await recorder.applyDelta(repo.root, delta, { say: () => {} }), { applied: 1, already: 0, skipped: 0 });
  writeFileSync(join(repo.root, fallback), fallbackRecord([a,b]));
  const mixed = start(main, "mixed-records", { [fallback]: JSON.stringify({ version: 2, files: ["restored"], policy: [
    { path: "new-policy", reasons: ["new reader"] },
  ] }), "results/independent.json": "{}\n" }, `record census and another row\n\nRecords-measured-at: ${main}\n`);
  repo.git(["update-ref", "refs/full-check/records/" + main.slice(0, 12), mixed]);
  const notes: string[] = [], rebased = landingReplay(git, stale, mixed, null, line => notes.push(line));
  assert.equal(rebased.state, "check", JSON.stringify(rebased));
  if (rebased.state !== "check") throw Error("mixed records did not replay");
  assert.equal(committedInventory(git, rebased.tip, fallback), fallbackRecord([]), "only retirements carry forward");
  assert.equal(committedInventory(git, rebased.tip, "results/independent.json"), "{}\n");
  assert.match(notes.join("\n"), /policy refresh left pending/);
  const changedBaseline = start(stale, "changed-baseline", { [fallback]: fallbackRecord([b]) });
  const outdated = landingReplay(git, changedBaseline, mixed, null, line => notes.push(line));
  assert.match(notes.at(-1)!, /full-gate inventory .*accepted baseline changed/);
  assert.equal(outdated.state, "check", "the independent row remains");
  repo.git(["update-ref", "refs/full-check/records/" + main.slice(0, 12), submission]);
  repo.git(["switch", "-q", "--detach", submission]);
  assert.equal(advanceMain(git, main, submission).ok, true);
  assert.equal(committedInventory(git, submission, fallback), fallbackRecord([]));
  assert.deepEqual(parseDiagnosticRecord(JSON.parse(committedInventory(git, main, diagnostics))).projects[TOOLING_PROJECT]?.modules, [marker, kept]);
  runFullGateCensus(repo.root, fullCensus, { record: true });
  const previous = parseDiagnosticRecord(JSON.parse(committedInventory(git, main, diagnostics)));
  writeTypeProjectRecord(join(repo.root, diagnostics), types(), previous);
  assert.equal(repo.git(["status", "--porcelain"]), "", "the standalone writers reproduce both blobs byte-for-byte");
});

test("the dry run and landing refuse a diagnostic rise, and the core refuses a new fallback path", async t => {
  const { repo, git, base, seed, start, check, measure, fullCensus } = fixture(t);
  const attempted = parseDiagnosticRecord(JSON.parse(seed));
  attempted.projects[TOOLING_PROJECT]!.counts[first] = 2;
  const submission = start(base, "diagnostic-rise", { [first]: broken + 'export const extra: number = "wrong";\n', [diagnostics]: serializeDiagnosticRecord(attempted) });
  const dry = join(repo.dir, "dry"), landed = join(repo.dir, "landing");
  const dryProblems = measure(landingInventoryPolicy(git, base), dry);
  assert.match(dryProblems.join("\n"), /tooling\/a\.ts: strict diagnostics rose from 1 to 2/);
  assert.equal(existsSync(dry), false, "a dry run emits no inventory");
  assert.equal(repo.git(["status", "--porcelain"]), "");
  assert.deepEqual((await check(base, submission, landed)).problems, dryProblems);
  assert.equal(repo.git(["rev-parse", "main"]), base);
  const fallbackRise = start(base, "fallback-rise", { "unplaced/new.data": "new\n", [fallback]: fallbackRecord([a, b, "unplaced/new.data"]) });
  const candidate = await check(base, fallbackRise, join(repo.dir, "fallback-landing"));
  assert.deepEqual(candidate.problems, []);
  assert.match(runFullGateCensus(repo.root, fullCensus).problems.join("\n"), /unplaced\/new\.data newly owes the full gate/);
});

test("an owned revert of the middle commit restores just its measured allowances", async t => {
  const { repo, git, base, start, check, fullCensus } = fixture(t);
  const parent = start(base, "batch", { [b]: null, [second]: null }, "retire b");
  const culprit = repo.commit({ [a]: null, [first]: null }, "retire a");
  const submission = repo.commit({ "README.md": "batch tip\n" }, "finish batch");
  const run = join(repo.dir, "retirement-run"), retired = await check(base, submission, run);
  assert.deepEqual(retired.problems, []);
  const retiredTip = publishInventories(git, retired.candidate, green(run)).tip;
  repo.git(["switch", "-q", "--detach", retiredTip]);
  const tip = repo.commit({ [fallback]: fallbackRecord([]) }, "the core published the retired census");
  assert.equal(advanceMain(git, base, tip).ok, true);
  const message = `Revert "retire a"\n\nThis reverts commit ${culprit}.\n`;
  const unowned = start(tip, "hand-typed", { [a]: "a\n", [first]: broken }, message);
  const hand = await check(tip, unowned, join(repo.dir, "unowned"), "full-check", true);
  assert.match(hand.problems.join("\n"), /tooling\/a\.ts: strict diagnostics rose/);
  assert.deepEqual(hand.observed, []);
  const unrelated = start(tip, "unrelated", { [a]: "a\n", [first]: broken, [b]: "b\n" }, message);
  const ref = "refs/full-check/reverts/" + culprit.slice(0, 12);
  repo.git(["update-ref", ref, unrelated]);
  assert.deepEqual((await check(tip, unrelated, join(repo.dir, "unrelated-run"), "full-check", true)).problems, []);
  const baseline = restoreFullGateAllowances(fallbackRecord([]), fullGateRetirements(fallbackRecord([a]), fallbackRecord([])));
  const unwanted = runFullGateCensus(repo.root, fullCensus, { baseline }).problems;
  assert.equal(unwanted.length, 1);
  assert.match(unwanted[0]!, /unplaced\/b\.data newly owes/);
  repo.git(["switch", "-q", "-c", "controller-revert", tip]);
  repo.git(["revert", "--no-edit", culprit]);
  const owned = repo.git(["rev-parse", "HEAD"]);
  repo.git(["update-ref", ref, owned]);
  const restoredRun = join(repo.dir, "restore-run"), restored = await check(tip, owned, restoredRun, "full-check", true);
  assert.deepEqual(restored.problems, []);
  assert.deepEqual(restored.observed, [parent, culprit]);
  const publication = publishInventories(git, restored.candidate, green(restoredRun));
  assert.equal(advanceMain(git, tip, publication.tip).ok, true);
  assert.equal(committedInventory(git, publication.tip, fallback), fallbackRecord([]));
  assert.deepEqual(runFullGateCensus(repo.root, fullCensus, { baseline }).problems, []);
  assert.deepEqual(parseDiagnosticRecord(JSON.parse(committedInventory(git, publication.tip, diagnostics))).projects[TOOLING_PROJECT]?.counts, { [first]: 1 });
});

test("altered writer bytes or a different published tree cannot satisfy the publication binding", async t => {
  const { repo, git, base, start, check } = fixture(t);
  const submission = start(base, "retire-for-binding", { [a]: null, [first]: null });
  const run = join(repo.dir, "binding-run"), checked = await check(base, submission, run);
  assert.deepEqual(checked.problems, []);
  const publication = publishInventories(git, checked.candidate, green(run));
  const forged = start(checked.candidate, "forged-publication", {
    [diagnostics]: committedInventory(git, publication.tip, diagnostics), "README.md": "different source\n",
  }, `Regenerate landing inventories\n\nLanding-inventories-for: ${checked.candidate}`);
  assert.throws(() => assertInventoryPublication(git, { ...publication, tip: forged }), /outside its tooling diagnostic inventory/);
  writeFileSync(join(run, "inventories", "tooling-types.json"), "{}");
  assert.throws(() => publishInventories(git, checked.candidate, green(run)), /validated inventory SHA-256 differs/);
});

test("a full-check records submission can nominate a pending type row for fresh regeneration", async t => {
  const { repo, git, seed, start, check } = fixture(t);
  const main = repo.commit({ [diagnostics]: serializeDiagnosticRecord({ version: 2, projects: {} }) }, "the project is pending");
  const forged = parseDiagnosticRecord(JSON.parse(seed));
  forged.projects[TOOLING_PROJECT]!.counts[first] = 9;
  forged.projects[TOOLING_PROJECT]!.source = "sha256:" + "a".repeat(64);
  const submitted = start(main, "records", { [diagnostics]: serializeDiagnosticRecord(forged) },
    `record pending types\n\nRecords-measured-at: ${main}\n`);
  assert.equal(landingReplay(git, main, submitted, null, () => {}).state, "withdrawn");
  repo.git(["update-ref", "refs/full-check/records/" + main.slice(0, 12), submitted]);
  const run = join(repo.dir, "owned-records"), owned = await check(main, submitted, run, "full-check");
  assert.deepEqual(owned.problems, []);
  assert.equal(owned.candidate, main);
  const { tip } = publishInventories(git, owned.candidate, green(run), commitMessage(git, submitted));
  assert.deepEqual(commitParents(git, tip), [main]);
  assert.match(commitMessage(git, tip), /^record pending types\n/);
  assert.equal(committedInventory(git, tip, diagnostics), seed, "the landing measures the nomination afresh");
});

test("a full-check revert of the inventory rollout needs no historical allowance or new writer", async t => {
  const { repo, git, base, start, check } = fixture(t, false);
  const rollout = start(base, "rollout", { [marker]: "export {};\n" });
  assert.equal(advanceMain(git, base, rollout).ok, true);
  repo.git(["switch", "-q", "-c", "rollout-revert", rollout]);
  repo.git(["revert", "--no-edit", rollout]);
  const revert = repo.git(["rev-parse", "HEAD"]);
  repo.git(["update-ref", "refs/full-check/reverts/" + rollout.slice(0,12), revert]);
  const result = await check(rollout, revert, join(repo.dir, "legacy-revert"), "full-check", true);
  assert.deepEqual(result.problems, []);
  assert.deepEqual(result.observed, []);
  assert.equal(keepCheckedDiagnostics(git, result.candidate, rollout).tip, result.candidate);
});
