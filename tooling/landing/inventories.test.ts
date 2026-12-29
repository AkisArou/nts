import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { closeSync, constants, existsSync, mkdirSync, openSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { basename, dirname, join, relative } from "node:path";
import { test, type TestContext } from "node:test";
import { fileURLToPath } from "node:url";
import { API } from "typescript/sync";
import { composeReverts, Git as FullCheckGit, LANDING_SPAN } from "../full-check/git.ts";
import { collectFullGateCensus, fullGateRetirements, restoreFullGateAllowances, runFullGateCensus } from "../gate/full-gate-census.ts";
import { fullGateFamily } from "../gate/full-gate-record-family.ts";
import { emitInventory, INVENTORY_STEPS, type InventoryPolicy } from "../gate/landing-inventory-output.ts";
import { parseDelta } from "../records/delta.ts";
import { createRecorder } from "../records/recorder-core.ts";
import { fileInput } from "../gate/reader-inputs/main.ts";
import { copyModuleClosure } from "../gate/module-closure-fixture.ts";
import { SourceFacts } from "../gate/source-facts.ts";
import { FutureStateVersionError } from "../gate/state-version.ts";
import { generatedJavaScript } from "../gate/generated-javascript.ts";
import { assertObservedGroupEmpty } from "../gate/process-group.ts";
import { ownMemoryEnv } from "../gate/test-memory.ts";
import { spawnTest, waitFor } from "../gate/test-wait.ts";
import { TYPE_PROJECTS, typeProjectName } from "../gate/tooling-type-projects.ts";
import { parseDiagnosticRecord, serializeDiagnosticRecord, TOOLING_PROJECT } from "../gate/tooling-type-records.ts";
import { checkTypeInventory, checkTypeProjects, writeTypeProjectRecord } from "../gate/tooling-types.ts";
import { advanceMain, committedInventory, commitMessage, commitParents, conflictedFiles, hasInventoryWriters, INVENTORY_PATHS, landingReplay } from "./git.ts";
import { assertInventoryPublication, keepCheckedDiagnostics, landingInventoryPolicy, observeToolingTypes, prepareInventoryPolicy, publishInventories } from "./inventories.ts";
import { liveQueueEffects, Queue, readLandedSpan } from "./queue.ts";
import type { Ran } from "./run.ts";
import { scratchRepo } from "./scratch-repo.ts";
import { drain, machineConfig, observeInventories, prepareTree, recoverInterruptedLanding, type Config } from "./service.ts";
import { certifyCandidateGroups } from "./candidate-environment.ts";
import { describeLandingStatus, reportLandingStatus } from "./status.ts";
import { createWithdrawalWatch } from "./withdrawal-watch.ts";

const SERVICE = new URL("./service.ts", import.meta.url);
const COMMAND_ENTRY = new URL("../differential/command-entry/main.ts", import.meta.url);
const QUEUE = new URL("./queue.ts", import.meta.url);
const WITHDRAWAL_WATCH = new URL("./withdrawal-watch.ts", import.meta.url);

const fallback = INVENTORY_PATHS["gate-inputs"], diagnostics = INVENTORY_PATHS["tooling-types"];
const a = "unplaced/a.data", b = "unplaced/b.data";
const first = "tooling/a.ts", second = "tooling/b.ts", kept = "tooling/keep.ts";
const marker = "tooling/gate/landing-inventory-output.ts";
const broken = 'export const value: number = "wrong";\n';
const configBase = { kind: "file", url: fileInput(new URL("../../tsconfig.base.json", import.meta.url)) } as const;

function fallbackRecord(files: string[]): string {
  return JSON.stringify({ version: 2, files, policy: [] }, null, 2) + "\n";
}

function fixture(t: TestContext, writers = true, extra: Record<string, string> = {}, production = false) {
  const repo = scratchRepo(t, "landing-inventories"), git = { root: repo.root, env: repo.env };
  const [baseConfig] = copyModuleClosure([configBase], repo.root);
  repo.git(["add", "--", baseConfig!]);
  const fullCensus = () => collectFullGateCensus(repo.git(["ls-files", "unplaced"]).split("\n").filter(Boolean),
    () => ({ full: true, reasons: ["fixture has no reader"] }), []);
  const types = () => checkTypeProjects(repo.root, TYPE_PROJECTS.filter(project => existsSync(join(repo.root, typeProjectName(project)))));
  repo.commit({
    [a]: "a\n", [b]: "b\n", [first]: broken, [second]: broken, [kept]: "export const kept = 1;\n",
    ...(writers ? { [marker]: "export {};\n" } : {}),
    [TOOLING_PROJECT]: JSON.stringify({ extends: "../" + baseConfig, compilerOptions: {
      rootDir: "..", types: [], allowJs: true, checkJs: true, noCheck: false, composite: false, incremental: false,
      declaration: false, declarationMap: false, emitDeclarationOnly: false, noEmit: true,
    }, include: ["**/*.ts"] }),
    [fallback]: fallbackRecord([a, b]), [diagnostics]: serializeDiagnosticRecord({ version: 2, projects: {} }),
    ...extra,
  }, "inventory fixture");
  writeTypeProjectRecord(join(repo.root, diagnostics), types(), { version: 2, projects: {} }, true);
  const seed = readFileSync(join(repo.root, diagnostics), "utf8");
  const base = repo.commit({ [diagnostics]: seed }, "accept fixture allowances");
  const tree = join(repo.dir, "landing-tree");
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
  const check = async (on: string, sha: string, run: string, by = "agent", first = false,
    landedSpan?: (culprit: string) => readonly string[] | undefined) => {
    const queue = new Queue(join(run, "queue"));
    queue.submit(sha, { by, first });
    const entry = queue.take()!;
    const replay = landingReplay(git, on, sha, null, () => {});
    assert.equal(replay.state, "check", JSON.stringify(replay));
    if (replay.state !== "check") throw Error("fixture did not replay");
    const observed: string[] = [], measurements: string[] = [];
    const observe = (revision: string) => {
      repo.git(["switch", "-q", "--detach", revision]);
      const body = observeToolingTypes(repo.root);
      assert.equal(repo.git(["status", "--porcelain"]), "");
      observed.push(revision);
      measurements.push(body);
      return body;
    };
    const policy = await prepareInventoryPolicy(git, on, entry, async (parent, culprit) => {
      if (!production) return { before: observe(parent), after: observe(culprit) };
      const config = machineConfig(repo.root, () => { throw Error("fixture measures only the inventory"); }, () => {}, () => null);
      const result = await observeInventories({ ...config, home: run, tree, target: join(run, "target"), env: ownMemoryEnv(join(run, "memory"), repo.env),
        prepare: revision => prepareTree(repo.root, tree, revision, repo.env) }, queue, entry, on, parent, culprit);
      assert.equal(result.audit.owner.commit, on);
      assert.deepEqual([result.audit.parent, result.audit.culprit], [parent, culprit]);
      assert.equal(repo.git(["rev-parse", "HEAD"], tree), culprit);
      assert.deepEqual(readdirSync(join(queue.checking()!.run!, "candidate-groups")), []);
      assert.deepEqual(JSON.parse(readFileSync(join(queue.checking()!.run!, "tooling-types-observations.json"), "utf8")), result.audit);
      observed.push(...result.audit.endpoints.map(row => row.revision));
      measurements.push(result.before, result.after);
      return result;
    }, landedSpan);
    repo.git(["switch", "-q", "--detach", replay.tip]);
    return { problems: measure(policy, run), candidate: replay.tip, observed, measurements, allowance: policy.baseline["tooling-types"]! };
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

test("an owned span restores the net diagnostic drop and regenerates the submitted inventory", async t => {
  const { repo, git, base, check, types } = fixture(t);
  const culprit = repo.commit({ "README.md": "culprit\n" }, "culprit");
  const middle = repo.commit({ [second]: broken + "export const second = missing;\n" }, "raise a count");
  const last = repo.commit({ [first]: "export const value = 0;\n", [second]: broken }, "drop two counts");
  const record = join(repo.root, diagnostics);
  writeTypeProjectRecord(record, types(), parseDiagnosticRecord(JSON.parse(readFileSync(record, "utf8"))));
  const inventory = repo.commit({ [diagnostics]: readFileSync(record, "utf8") }, "Regenerate landing inventories");
  const main = repo.commit({ later: "unrelated\n" }, "another landing");
  const home = join(repo.dir, "landings"), queue = new Queue(home), span = [culprit, middle, last, inventory];
  queue.answer(queue.submit(inventory), { state: "landed", message: "landed", base, tip: inventory, commits: span });
  queue.answer(queue.submit(main), { state: "landed", message: "landed", base: inventory, tip: main, commits: [main] });
  const landingSpan = (sha: string) => readLandedSpan(sha, home);
  const message = (commits: readonly string[]) =>
    `Revert "culprit"\n\n${commits.map(sha => `This reverts commit ${sha}.\n`).join("")}\n${LANDING_SPAN}${base} ${commits.at(-1)}\n`;
  const composer = new FullCheckGit(repo.root, repo.env);
  const made = composeReverts(composer, main, [culprit], (_culprit, commits) => message(commits),
    undefined, new Map([[culprit, { parent: base, tip: inventory, commits: span }]]));
  assert.ok("commit" in made, JSON.stringify(made));
  const ref = "refs/full-check/reverts/" + culprit.slice(0, 12);
  const forged = composer.run(["commit-tree", composer.run(["rev-parse", `${made.commit}^{tree}`]), "-p", main, "-F", "-"], message([...span, main]));
  repo.git(["update-ref", ref, forged]);
  const rejected = await check(main, forged, join(repo.dir, "forged-span"), "full-check", true, landingSpan);
  assert.deepEqual(rejected.observed, [base, culprit]);
  assert.match(rejected.problems.join("\n"), /tooling\/a\.ts: strict diagnostics rose from 0 to 1/);

  repo.git(["update-ref", ref, made.commit]);
  const run = join(repo.dir, "span"), result = await check(main, made.commit, run, "full-check", true, landingSpan);
  assert.deepEqual(result.observed, [base, inventory]);
  assert.deepEqual(result.problems, []);
  const counts = (body: string) => parseDiagnosticRecord(JSON.parse(body)).projects[TOOLING_PROJECT]!.counts;
  assert.deepEqual(counts(result.allowance), { [first]: 1, [second]: 1 }, "the temporary count increase grants no allowance");
  assert.equal(committedInventory(git, result.candidate, diagnostics), committedInventory(git, main, diagnostics));
  const published = publishInventories(git, result.candidate, green(run));
  assert.deepEqual(counts(committedInventory(git, published.tip, diagnostics)), { [first]: 1, [second]: 1 });
});

function historicalFixture(t: TestContext) {
  const bindingsProject = typeProjectName(TYPE_PROJECTS[1]!);
  const internal = "runtime/node/internal/bindings.node.mjs", processBinding = "runtime/node/process/bindings.node.mjs";
  // The nextTick hunks in 229fc6ce86 and e00c276d32, with unrelated bindings omitted.
  const oldInternal = "globalThis.nts_next_tick = (callback, args) => { process.nextTick(callback, ...(args ?? [])); };\n";
  const newInternal = "globalThis.nts_next_tick = (callback) => { process.nextTick(callback); };\n";
  const internalHeader = "/** @type {{ nextTick(callback: unknown, ...args: unknown[]): void }} */\nconst process = { nextTick() {} };\n";
  const oldProcess = `globalThis.nts_next_tick = (callback, args) => {
  plainNextTick((...received) => {
    try { callback(...received); }
    catch (e) { if (!globalThis.process?._fatalException?.(e)) throw e; }
  }, args);
};
`;
  const newProcess = `globalThis.nts_next_tick = (callback) => {
  plainNextTick(() => {
    try { callback(); }
    catch (e) { if (!globalThis.process?._fatalException?.(e)) throw e; }
  });
};
`;
  const processHeader = 'import "../internal/bindings.node.mjs";\nconst plainNextTick = globalThis.nts_next_tick;\n';
  const f = fixture(t, false, {
    [bindingsProject]: JSON.stringify({ compilerOptions: { strict: true, noEmit: true, allowJs: true, checkJs: true, types: [] }, include: ["**/bindings.node.mjs"] }),
    [internal]: internalHeader + oldInternal, [processBinding]: processHeader + oldProcess,
  }, true);
  const { repo, git, base: parent, types } = f;
  const culprit = repo.commit({ [internal]: internalHeader + newInternal, [processBinding]: processHeader + newProcess }, "use managed nextTick closures");
  assert.equal(hasInventoryWriters(git, parent), false);
  assert.equal(hasInventoryWriters(git, culprit), false);
  const record = join(repo.root, diagnostics);
  writeTypeProjectRecord(record, types(), parseDiagnosticRecord(JSON.parse(readFileSync(record, "utf8"))));
  const tip = repo.commit({ [diagnostics]: readFileSync(record, "utf8"), [marker]: "export {};\n" }, "publish the measured diagnostic limits");
  const revertRef = "refs/full-check/reverts/" + culprit.slice(0, 12);
  repo.git(["switch", "-q", "-c", "controller-revert", tip]);
  repo.git(["revert", "--no-edit", culprit]);
  const revert = repo.git(["rev-parse", "HEAD"]);
  return { ...f, parent, culprit, tip, revert, revertRef, bindingsProject, internal, processBinding, internalHeader, processHeader, oldInternal, oldProcess };
}

test("the 4772ee2731 revert restores only the diagnostics removed by its pre-writer culprit", async t => {
  const { repo, git, parent, culprit, tip, revert, revertRef, bindingsProject, internal, processBinding, internalHeader, processHeader, oldInternal, oldProcess, start, check } = historicalFixture(t);
  const unowned = await check(tip, revert, join(repo.dir, "unowned"), "full-check", true);
  assert.deepEqual(unowned.observed, []);
  assert.equal(unowned.problems.length, 2);

  repo.git(["update-ref", revertRef, revert]);
  const exact = await check(tip, revert, join(repo.dir, "exact"), "full-check", true);
  assert.deepEqual(exact.observed, [parent, culprit]);
  const counts = (body: string) => parseDiagnosticRecord(JSON.parse(body)).projects[bindingsProject]!.counts;
  const before = counts(exact.measurements[0]!), after = counts(exact.measurements[1]!);
  assert.equal(before[internal]! - after[internal]!, 1);
  assert.equal(before[processBinding]! - after[processBinding]!, 2);
  assert.deepEqual(counts(exact.allowance), before);
  assert.deepEqual(exact.problems, []);

  const extra = 'export const extra = missing;\n';
  const message = commitMessage(git, revert);
  const excess = start(tip, "excess-revert", { [internal]: internalHeader + oldInternal + extra, [processBinding]: processHeader + oldProcess }, message);
  repo.git(["update-ref", revertRef, excess]);
  assert.deepEqual((await check(tip, excess, join(repo.dir, "excess"), "full-check", true)).problems, [
    `${bindingsProject}: ${internal}: strict diagnostics rose from ${before[internal]} to ${before[internal]! + 1}`,
  ]);

  const tightened = parseDiagnosticRecord(JSON.parse(committedInventory(git, tip, diagnostics)));
  tightened.projects[bindingsProject]!.counts[internal] = after[internal]! - 1;
  const tightenedTip = start(tip, "tightened-limits", { [diagnostics]: serializeDiagnosticRecord(tightened) });
  repo.git(["update-ref", revertRef, revert]);
  const tighter = await check(tightenedTip, revert, join(repo.dir, "tightened"), "full-check", true);
  assert.deepEqual(tighter.problems, [
    `${bindingsProject}: ${internal}: strict diagnostics rose from ${before[internal]! - 1} to ${before[internal]}`,
  ]);
});

function observationProcess(t: TestContext, f: ReturnType<typeof historicalFixture>, checkerFifo?: string, withdrawAfterRestart = false) {
  const { repo, tip, parent, culprit, revert } = f;
  const tree = join(repo.dir, "control-tree"), home = join(repo.dir, "control-landing");
  const queue = new Queue(home);
  const entry = queue.submit(revert, { by: "full-check", first: true });
  queue.take();
  const driver = join(repo.dir, "observe.mjs");
  writeFileSync(driver, generatedJavaScript(`
    import { renameSync, symlinkSync } from 'node:fs';
    import { join } from 'node:path';
    import { runAsCommand } from ${JSON.stringify(COMMAND_ENTRY.href)};
    import { machineConfig, observeInventories, prepareTree } from ${JSON.stringify(SERVICE.href)};
    import { Queue } from ${JSON.stringify(QUEUE.href)};
    import { createWithdrawalWatch, WithdrawalRequested } from ${JSON.stringify(WITHDRAWAL_WATCH.href)};

    runAsCommand(import.meta.url, async () => {
      const [root, tree, home, tip, parent, culprit, fifo, withdrawAfterRestart] = process.argv.slice(2);
      const queue = new Queue(home), entry = queue.checking();
      const watch = withdrawAfterRestart ? undefined : createWithdrawalWatch(queue, error => { throw error; });
      const cancellation = watch?.entry(entry.id);
      const config = machineConfig(root, () => { throw Error('unexpected selection'); }, () => {}, () => null);
      try {
        await observeInventories({ ...config, home, tree, target: join(home, 'target'), prepare(revision) {
          prepareTree(root, tree, revision);
          if (fifo && revision === parent) {
            const project = join(tree, ${JSON.stringify(TOOLING_PROJECT)});
            renameSync(project, project + '.original');
            symlinkSync(fifo, project);
          }
        } }, queue, entry, tip, parent, culprit, cancellation && { ...cancellation, hold: reason => console.error(reason) });
        throw Error('observation finished without cancellation');
      } catch (error) {
        if (!(error instanceof WithdrawalRequested)) throw error;
        process.stdout.write(error.message);
      } finally { cancellation?.close(); watch?.close(); }
    });
  `));
  return { tree, queue, entry, start() {
    const child = spawn(process.execPath, [driver, repo.root, tree, home, tip, parent, culprit, checkerFifo ?? "", ...(withdrawAfterRestart ? ["withdraw-after-restart"] : [])], {
      env: ownMemoryEnv(join(home, "memory"), repo.env), stdio: ["ignore", "pipe", "pipe"],
    });
    let stdout = "", stderr = "";
    child.stdout.setEncoding("utf8").on("data", part => { stdout += part; });
    child.stderr.setEncoding("utf8").on("data", part => { stderr += part; });
    const ended = once(child, "close").then(([status, signal]) => ({ status, signal, stdout, stderr }));
    const stopped = () => child.exitCode !== null || child.signalCode !== null ? `observer service stopped: ${stderr}` : undefined;
    t.after(async () => { if (!stopped()) child.kill("SIGTERM"); await ended; });
    return { child, ended, stopped };
  } };
}

function makeFifo(path: string, env: NodeJS.ProcessEnv): void {
  const result = spawnTest("mkfifo", [path], { env, encoding: "utf8" });
  assert.equal(result.status, 0, result.stderr);
}

async function fifoWriter(path: string, stopped: () => string | undefined): Promise<number> {
  let fd: number | undefined;
  await waitFor("the controlled tool to open its FIFO", () => {
    try { fd = openSync(path, constants.O_WRONLY | constants.O_NONBLOCK); return true; }
    catch (error) { if ((error as NodeJS.ErrnoException).code === "ENXIO") return false; throw error; }
  }, { stopped });
  return fd!;
}

test("withdrawal lets a historical Git checkout finish with its index lock held", async t => {
  const f = historicalFixture(t), { repo } = f;
  const { tree, queue, entry, start } = observationProcess(t, f);
  prepareTree(repo.root, tree, f.tip, repo.env);
  const release = join(repo.dir, "checkout-release"), attributes = join(repo.dir, "attributes");
  makeFifo(release, repo.env);
  writeFileSync(attributes, `${f.internal} filter=inventory-barrier\n`);
  repo.git(["config", "core.attributesFile", attributes], tree);
  repo.git(["config", "filter.inventory-barrier.smudge", `sh -c 'cat "$1" >/dev/null && cat' sh "${release}"`], tree);
  repo.git(["config", "filter.inventory-barrier.required", "true"], tree);
  const indexLock = repo.git(["rev-parse", "--path-format=absolute", "--git-path", "index.lock"], tree);
  const { ended, stopped } = start();
  const releaseFd = await fifoWriter(release, stopped);
  try {
    assert.equal(existsSync(indexLock), true, "Git owns the checkout index lock at withdrawal");
    assert.equal(queue.withdraw(entry.id), "requested");
  } finally { closeSync(releaseFd); }
  const result = await ended;
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stdout, /withdrawal requested/);
  assert.equal(repo.git(["rev-parse", "HEAD"], tree), f.parent, "the historical checkout completed");
  assert.equal(existsSync(indexLock), false);
  const run = queue.checking()!.run!;
  assert.equal(existsSync(join(run, "candidate-groups")), false, "withdrawal fenced checker launch");
  repo.git(["config", "--unset", "core.attributesFile"], tree);
  prepareTree(repo.root, tree, f.culprit, repo.env);
  assert.equal(repo.git(["rev-parse", "HEAD"], tree), f.culprit);
});

for (const withdraw of [false, true]) test(withdraw
  ? "retry followed by withdrawal cannot requeue a retained historical observation"
  : "a main-process SIGHUP joins and certifies the historical checker before checkout reuse", async t => {
  const f = historicalFixture(t), { repo } = f;
  const checkerFifo = join(repo.dir, "checker-config");
  makeFifo(checkerFifo, repo.env);
  // The withdrawal arm models a restarted service inspecting a live receipt.
  // Only that service consumes the marker, once the old checker has drained.
  const { tree, queue, entry, start } = observationProcess(t, f, checkerFifo, withdraw);
  const { child, ended, stopped } = start();
  const writer = await fifoWriter(checkerFifo, stopped);
  const groups = join(queue.checking()!.run!, "candidate-groups");
  const config = machineConfig(repo.root, () => { throw Error("fixture measures only the inventory"); }, () => {}, () => null);
  const recovery = { ...config, home: queue.home, tree, env: repo.env };
  const watch = createWithdrawalWatch(queue, error => { throw error; });
  const recover = () => recoverInterruptedLanding(recovery, queue, watch, reason => { throw Error(reason); });
  const copies = () => queue.waiting().filter(row => row.id === entry.id).length + Number(queue.checking()?.id === entry.id);
  try {
    const [receipt] = readdirSync(groups);
    const birth: unknown = JSON.parse(readFileSync(join(groups, receipt!), "utf8"));
    assert.throws(() => certifyCandidateGroups(groups), /has not drained: live member/);
    const [held] = await recover();
    assert.ok(held);
    assert.equal(held.state, "held");
    assert.match(held.message, /cannot certify recovered tooling-types observation/);
    assert.equal(queue.checking()?.id, entry.id, "a live receipt retains checkout ownership after restart");
    assert.equal(copies(), 1);
    const heldRows = queue.held();
    const heldResult = queue.result(entry.id);
    assert.throws(() => queue.retry(entry.id), { message: `still checking under ${entry.id}; its check cannot be retried` });
    assert.deepEqual(queue.held(), heldRows);
    assert.deepEqual(queue.result(entry.id), heldResult);
    assert.equal(copies(), 1);
    if (withdraw) {
      assert.equal(queue.withdraw(entry.id), "requested");
      assert.equal((await recover())[0]?.state, "held", "withdrawal waits for the recorded checker");
      assert.equal(queue.withdrawRequested(entry.id), true);
      assert.equal(copies(), 1);
    }
    assert.equal(child.kill("SIGHUP"), true);
    const result = await ended;
    assert.equal(result.status, 129, result.stderr);
    assertObservedGroupEmpty(birth);
    assert.deepEqual(readdirSync(groups), [], "shutdown removed the receipt only after certification");
    const recovered = await recover();
    assert.equal(queue.checking(), null, "recovery unlocked the checkout after certification");
    assert.deepEqual(queue.held(), []);
    assert.throws(() => queue.retry(entry.id), /no held change/);
    assert.equal(copies(), withdraw ? 0 : 1);
    if (withdraw) {
      assert.deepEqual(recovered.map(row => row.state), ["withdrawn"]);
      assert.equal(queue.result(entry.id)?.state, "withdrawn");
      assert.equal(queue.withdrawRequested(entry.id), false);
      assert.equal(queue.take(), null, "withdrawal left no waiting copy for the service to take");
    } else {
      assert.deepEqual(recovered, []);
      assert.equal(queue.take()?.id, entry.id);
      assert.equal(copies(), 1);
    }
  } finally { watch.close(); closeSync(writer); }
  assert.equal(repo.git(["rev-parse", "HEAD"], tree), f.parent, "shutdown started no second endpoint");
  prepareTree(repo.root, tree, f.culprit, repo.env);
  assert.equal(repo.git(["rev-parse", "HEAD"], tree), f.culprit);
});

async function interruptQueueWrite(home: string, sequence: string[], at: number,
  advance: (queue: Queue) => unknown, now = liveQueueEffects.now) {
  const cut = Error("interrupted after " + sequence[at]), observed: string[] = [];
  const updated = (action: string, path: string) => {
    const record = dirname(path) === home ? basename(path) : basename(dirname(path));
    observed.push(`${action} ${record}`);
    if (observed.length === at + 1) throw cut;
  };
  const fault = new Queue(home, { ...liveQueueEffects, now,
    record(path, value, lock) { liveQueueEffects.record(path, value, lock); updated("write", path); },
    remove(path, lock) {
      const present = existsSync(path);
      liveQueueEffects.remove(path, lock);
      if (present) updated("unlink", path);
    },
  });
  await assert.rejects(async () => advance(fault), error => error === cut);
  assert.deepEqual(observed, sequence.slice(0, at + 1));
}

test("withdrawal survives every durable write boundary of a recovered observation", async t => {
  const { repo, tip, revert, culprit } = historicalFixture(t);
  const config = machineConfig(repo.root, () => { throw Error("fixture measures only recovery"); }, () => {}, () => null);
  const requeue = ["write queue", "unlink held", "unlink checking.json"];
  const answer = ["write results", "unlink queue", "unlink held", "unlink withdraw", "unlink checking.json"];
  const recover = async (queue: Queue) => {
    const watch = createWithdrawalWatch(queue, error => { throw error; });
    try { return await recoverInterruptedLanding({ ...config, home: queue.home, env: repo.env }, queue, watch, reason => { throw Error(reason); }); }
    finally { watch.close(); }
  };
  const finish = async (home: string, id: string, next: string) => {
    const restarted = new Queue(home), before = restarted.result(id);
    await recover(restarted);
    const copies = [...restarted.waiting(), ...restarted.held(), restarted.checking()].filter(row => row?.id === id);
    assert.deepEqual(copies, []);
    const answers = restarted.results().filter(row => row.id === id);
    assert.equal(answers.length, 1);
    assert.equal(answers[0]!.state, "withdrawn");
    if (before?.state === "withdrawn") assert.deepEqual(answers[0], before, "recovery preserves the durable answer");
    assert.equal(restarted.withdrawRequested(id), false);
    assert.equal(restarted.take()?.id, next);
    assert.equal(restarted.take(), null);
  };
  for (const [phase, writes] of [["requeue", requeue], ["answer", answer]] as const) {
    for (const [index, boundary] of writes.entries()) await t.test(`${phase} after ${boundary}`, async () => {
      const home = join(repo.dir, phase, String(index));
      const queue = new Queue(home);
      const entry = queue.submit(revert, { by: "full-check", first: true });
      const next = queue.submit(culprit);
      queue.take();
      const run = join(home, "runs", "inventory-revert-drained");
      mkdirSync(join(run, "candidate-groups"), { recursive: true });
      const checking = queue.update({ base: tip, tip: revert, run });
      queue.answer(checking, { state: "held", message: "fixture observer was retained", run }, { retainChecking: true });

      await interruptQueueWrite(home, requeue, phase === "requeue" ? index : 0, recover);
      const reopened = new Queue(home);
      assert.equal(reopened.withdraw(entry.id), reopened.checking() ? "requested" : "withdrawn");
      if (phase === "answer") await interruptQueueWrite(home, answer, index, recover);
      await finish(home, entry.id, next.id);
    });
  }
  // A change put back returns to its own key, so an interrupted take leaves no second one; an interrupted retry does.
  for (const [origin, alternates] of [["take", 0], ["retry", 1]] as const) await t.test(`alternate waiting key after interrupted ${origin}`, async () => {
    const home = join(repo.dir, "alternate", origin);
    let stamp = "2026-01-01T00:00:00.000Z";
    const now = () => stamp;
    const queue = new Queue(home, { ...liveQueueEffects, now });
    const entry = queue.submit(revert, origin === "retry" ? { by: "full-check", first: true } : {});
    stamp = "2026-01-01T00:00:01.000Z";
    const next = queue.submit(revert);
    if (origin === "take") {
      await interruptQueueWrite(home, ["write checking.json"], 0, fault => fault.take(), now);
      await recover(new Queue(home));
    } else {
      queue.answer(queue.take()!, { state: "held", message: "fixture revert awaiting retry" });
      await interruptQueueWrite(home, ["write queue"], 0, fault => fault.retry(entry.id), now);
      stamp = "2026-01-01T00:00:02.000Z";
      queue.retry(entry.id);
    }
    const checked = queue.take()!;
    assert.equal(checked.id, entry.id);
    const alternate = queue.waiting().filter(row => row.id === entry.id);
    assert.equal(alternate.length, alternates);
    for (const other of alternate) assert.notDeepEqual([other.first, other.queued_at], [checked.first, checked.queued_at]);
    assert.equal(queue.withdraw(entry.id), "requested");
    await interruptQueueWrite(home, answer, 0, recover);
    await finish(home, entry.id, next.id);
  });
  for (const [name, invalid] of [["malformed JSON", "{"], ["missing ID", '{"version":1}']] as const) {
    await t.test(`withdrawal refuses a waiting record with ${name}`, async () => {
      const home = join(repo.dir, "unreadable", name), queue = new Queue(home);
      const entry = queue.submit(revert, { first: true }), next = queue.submit(revert);
      await interruptQueueWrite(home, ["write checking.json"], 0, fault => fault.take());
      assert.equal(queue.checking()?.id, entry.id);
      const directory = join(home, "queue");
      const file = join(directory, readdirSync(directory).find(path => path.endsWith(`${entry.id}.json`))!);
      const original = readFileSync(file, "utf8");
      writeFileSync(file, invalid);
      assert.equal(queue.withdraw(entry.id), "requested");
      const marker = queue.withdrawalMarker(entry.id);
      await assert.rejects(recover(queue), { message: `cannot read waiting submission ID from ${file}`, path: file });
      assert.equal(readFileSync(file, "utf8"), invalid);
      assert.equal(queue.checking()?.id, entry.id);
      assert.equal(queue.withdrawalMarker(entry.id), marker);
      assert.equal(queue.result(entry.id), null);
      writeFileSync(file, original);
      await finish(home, entry.id, next.id);
    });
  }
});

test("landing queue operations do not reach the status projection", () => {
  const root = fileURLToPath(new URL("../..", import.meta.url));
  const status = new URL("./status.ts", import.meta.url).href;
  const imports = new Set([SERVICE.href, QUEUE.href, WITHDRAWAL_WATCH.href]);
  const api = new API({ cwd: root });
  try {
    for (const url of imports) {
      assert.notEqual(url, status, "operational readers cannot import the status projection");
      const file = fileURLToPath(url), source = readFileSync(file, "utf8");
      const lease = api.createSourceFile(file, source);
      try {
        const facts = new SourceFacts(relative(root, file), source, lease.sourceFile);
        for (const specifier of facts.hostModuleImports()) imports.add(new URL(specifier, url).href);
      } finally { lease.dispose(); }
    }
  } finally { api.close(); }
});

test("the service retains a checked withdrawal while its alternate waiting row is unreadable", async t => {
  const { repo, tip, revert, culprit } = historicalFixture(t);
  const future = '{ "version": 2, "id": "opaque", "extra": true }\n';
  for (const [name, invalid] of [["valid bytes", undefined], ["malformed JSON", "{"], ["missing ID", '{"version":1}'], ["future version", future], ["ordinary failure", undefined]] as const) {
    await t.test(name, async t => {
      const home = join(repo.dir, "live-withdrawal", name), queue = new Queue(home);
      const ordinary = name === "ordinary failure";
      const entry = queue.submit(revert, { first: ordinary });
      if (!ordinary) {
        // The interrupted retry left a second key behind. The service will
        // take the earlier one before we change any bytes of the other.
        const at = (second: number) => () => `2026-01-01T00:00:0${second}.000Z`;
        queue.answer(queue.take()!, { state: "held", message: "fixture change awaiting retry" });
        await interruptQueueWrite(home, ["write queue"], 0, fault => fault.retry(entry.id), at(1));
        new Queue(home, { ...liveQueueEffects, now: at(2) }).retry(entry.id);
      }
      const file = join(home, "queue", readdirSync(join(home, "queue")).sort().at(-1)!);
      const original = readFileSync(file, "utf8");
      const next = queue.submit(culprit);
      const versionRefused = invalid === future;
      const reason = versionRefused ? `${file}: unsupported future state version 2; this reader supports through 1; left untouched`
        : `cannot read waiting submission ID from ${file}`;
      let marker: string | undefined;
      let owner: string | undefined;
      const logs: string[] = [];
      const unexpected = () => assert.fail("fixture only runs the withdrawal answer and recovery");
      const config: Config = {
        root: repo.root, home, tree: join(home, "tree"), target: join(home, "target"),
        remote: null, pool: null, env: ownMemoryEnv(home, repo.env),
        select: unexpected, holdSelection: unexpected, prepare: unexpected, runSteps: unexpected,
        watchWithdrawals: createWithdrawalWatch, log: line => logs.push(line),
        effects: {
          git: {
            revParse: () => tip, isAncestor: unexpected,
            hasCommit(_git, sha) {
              if (sha === culprit) return false;
              assert.equal(sha, revert);
              assert.equal(queue.checking()?.id, entry.id);
              assert.equal(queue.checking()?.first, true);
              if (ordinary) throw Error(reason);
              assert.equal(readFileSync(file, "utf8"), original);
              if (invalid !== undefined) writeFileSync(file, invalid);
              assert.equal(queue.withdraw(entry.id), "requested");
              owner = readFileSync(join(home, "checking.json"), "utf8");
              marker = queue.withdrawalMarker(entry.id);
              assert.ok(marker);
              return true;
            },
            replay: unexpected, changedPaths: unexpected, treeOf: unexpected, advance: unexpected,
            push: unexpected, pushed: unexpected, deleteBranch: unexpected, commits: unexpected,
          },
          queue: home => new Queue(home), lock: () => ({ release() {} }), disk: () => ({ read: unexpected }),
          wallNow: unexpected, waitForDisk: unexpected, closeRecovered: unexpected, recordCosts: unexpected,
          verdict: unexpected, prune: () => [], slices: () => [], landingProtection: () => 0,
        },
      };
      const first = await drain(config);
      if (invalid !== undefined) {
        const message = `service held: ${reason}; restore the original bytes at that path, then restart nts-landing-check`;
        const assertRetained = (drained: typeof first) => {
          assert.deepEqual({
            drain: drained.state, owner: queue.checking()?.id ?? null,
            bytes: existsSync(file) ? readFileSync(file, "utf8") : null,
            marker: queue.withdrawalMarker(entry.id), answer: queue.result(entry.id)?.state ?? null,
            nextWaiting: readdirSync(join(home, "queue")).some(name => name.endsWith(`${next.id}.json`)),
          }, { drain: "held", owner: entry.id, bytes: invalid, marker, answer: "held", nextWaiting: true }, "the only answer is the one retried before this check");
          assert.equal(readFileSync(join(home, "checking.json"), "utf8"), owner);
          assert.deepEqual(drained.answered, []);
          assert.equal(queue.status().message, message);
          assert.ok(logs.includes(message));
        };
        assertRetained(first);
        assertRetained(await drain(config));
        if (versionRefused) {
          const refused = (error: unknown) => error instanceof FutureStateVersionError && error.file === file;
          assert.throws(() => queue.waiting(), refused);
          assert.throws(() => queue.withdraw(next.id), refused);
        }
        const model = describeLandingStatus(queue, null, Date.parse(queue.status().at), () => tip);
        assert.ok(model.waiting.some(row => row.id === next.id));
        const output: string[] = [];
        const log = t.mock.method(console, "log", (line: string) => output.push(line));
        try {
          assert.equal(reportLandingStatus(model, { pool: { dir: home, statusTrees: () => [] } }), 0);
          const text = output.pop()!;
          assert.ok(text.includes(message));
          if (versionRefused) assert.ok(text.includes(`unreadable waiting record: ${reason}`));
          assert.equal(reportLandingStatus(model, { json: true }), 0);
          const json = JSON.parse(output.pop()!);
          assert.equal(json.version, 2);
          assert.deepEqual(json.service, { ...model.service, state: "held", message });
          assert.deepEqual(json.waitingDiagnostics, versionRefused ? [reason] : undefined);
        } finally { log.mock.restore(); }
        writeFileSync(file, original);
      }
      const finished = invalid === undefined ? first : await drain(config);
      assert.equal(finished.state, "drained");
      const answer = ordinary ? "held" : "withdrawn";
      assert.deepEqual(finished.answered.map(row => [row.id, row.state]), [[entry.id, answer], [next.id, "refused"]]);
      assert.equal(queue.result(entry.id)?.state, answer);
      if (ordinary) assert.equal(queue.result(entry.id)!.message, `held: the check could not finish: ${reason}`);
      assert.equal(queue.checking(), null);
      assert.equal(queue.withdrawalMarker(entry.id), undefined);
      assert.equal(existsSync(file), false);
      assert.deepEqual(queue.waiting(), []);
      assert.equal(queue.status().state, "idle");
    });
  }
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

test("a full-check revert of the inventory rollout keeps the accepted diagnostic bytes", async t => {
  const { repo, git, base, start, check } = fixture(t, false);
  const rollout = start(base, "rollout", { [marker]: "export {};\n" });
  assert.equal(advanceMain(git, base, rollout).ok, true);
  repo.git(["switch", "-q", "-c", "rollout-revert", rollout]);
  repo.git(["revert", "--no-edit", rollout]);
  const revert = repo.git(["rev-parse", "HEAD"]);
  repo.git(["update-ref", "refs/full-check/reverts/" + rollout.slice(0,12), revert]);
  const result = await check(rollout, revert, join(repo.dir, "legacy-revert"), "full-check", true);
  assert.deepEqual(result.problems, []);
  assert.deepEqual(result.observed, [base, rollout]);
  assert.equal(keepCheckedDiagnostics(git, result.candidate, rollout).tip, result.candidate);
});
