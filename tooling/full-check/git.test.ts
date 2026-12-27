// node --test tooling/full-check/git.test.ts
//
// Ranges along first parents, the reverts a range holds, and a commit with
// culprits reverted made in the object store alone.
import assert from "node:assert/strict";
import { test } from "node:test";
import { createHash } from "node:crypto";
import { inventories } from "../landing/git.ts";
import { RECORDS, recordPath } from "../differential/oracle-record-paths.ts";
import { CENSUS_RECORD_VERSION, CENSUS_STORE, CENSUS_VERSION, censusIdentities, censusInventory, censusRecord } from "../records/memory-census.ts";
import { PENDING_WHEN_ABSENT_DIRECTORIES, pendingWhenAbsent } from "../records/pending-when-absent.ts";
import { composeReverts, firstParents, RevertExecutionError, revertedBy, revertsIn, revertTree } from "./git.ts";
import { repository } from "./repository-fixture.ts";

test("a range is main's first parents, oldest first", t => {
  const repo = repository(t);
  const base = repo.commit({ "a": "0\n" }, "base");
  const one = repo.commit({ "a": "1\n" }, "one");
  const two = repo.commit({ "a": "2\n" }, "two");
  assert.deepEqual(firstParents(repo.git, base, two), [one, two]);
  assert.deepEqual(firstParents(repo.git, two, two), []);
});

test("only exit 1 is a negative Git ancestry answer", t => {
  const { git, commit } = repository(t);
  const base = commit({ source: "good\n" }, "base");
  const tip = commit({ source: "red\n" }, "tip");
  assert.equal(git.isAncestor(base, tip), true);
  assert.equal(git.isAncestor(tip, base), false);
  for (const result of [
    { status: 128, stdout: "", stderr: "failed to read the graph" },
    { status: null, stdout: "", stderr: "", signal: "SIGTERM" },
  ]) {
    git.try = () => result;
    assert.throws(() => git.isAncestor(base, tip), RevertExecutionError);
  }
});

test("a missing revision or a root parent is distinct from a Git read failure", t => {
  const { git, commit } = repository(t);
  const base = commit({ source: "good\n" }, "root");
  assert.equal(git.commit("refs/heads/absent"), null);
  assert.equal(git.firstParent(base), null);
  for (const result of [
    { status: 128, stdout: "", stderr: "failed to read an object" },
    { status: 1, stdout: "", stderr: "failed to read an object" },
    { status: null, stdout: "", stderr: "", signal: "SIGTERM" },
  ]) {
    git.try = () => result;
    assert.throws(() => git.commit("refs/heads/absent"), RevertExecutionError);
    assert.throws(() => git.firstParent(base), RevertExecutionError);
  }
});

test("a revert in the range closes its culprit's window; a revert of the revert does not reopen it", t => {
  const repo = repository(t);
  const base = repo.commit({ "a": "0\n" }, "base");
  const culprit = repo.commit({ "b": "bad\n" }, "culprit");
  repo.git.run(["revert", "--no-edit", culprit]);
  const revert = repo.git.run(["rev-parse", "HEAD"]);
  repo.git.run(["revert", "--no-edit", revert]);
  const again = repo.git.run(["rev-parse", "HEAD"]);
  assert.deepEqual(revertedBy(repo.git.run(["log", "-1", "--format=%B", revert])), [culprit]);
  const range = firstParents(repo.git, base, again);
  assert.deepEqual([...revertsIn(repo.git, range)], [[culprit, revert], [revert, again]]);
});

test("a composition reverts culprits on top of a base without touching a tree, and refuses one that conflicts", t => {
  const repo = repository(t);
  repo.commit({ "x": "x0\n", "y": "y0\n" }, "base");
  const first = repo.commit({ "x": "x1\n" }, "first culprit");
  const second = repo.commit({ "y": "y1\n" }, "second culprit");
  const tip = repo.commit({ "z": "z\n" }, "later");
  const status = repo.git.run(["status", "--porcelain"]);
  const composed = composeReverts(repo.git, tip, [first, second], culprit => `take out ${culprit}\n`);
  assert.ok("commit" in composed);
  if (!("commit" in composed)) return;
  assert.equal(repo.git.run(["show", `${composed.commit}:x`]), "x0");
  assert.equal(repo.git.run(["show", `${composed.commit}:y`]), "y0");
  assert.equal(repo.git.run(["show", `${composed.commit}:z`]), "z");
  assert.equal(repo.git.run(["rev-list", "--count", `${tip}..${composed.commit}`]), "2", "one commit per culprit, newest reverted first");
  assert.equal(repo.git.run(["rev-parse", "HEAD"]), tip, "HEAD, the index and the tree are untouched");
  assert.equal(repo.git.run(["status", "--porcelain"]), status);
  assert.equal(repo.git.run(["for-each-ref", "--contains", composed.commit]), "", "no ref holds it");

  const over = repo.commit({ "x": "x2\n" }, "builds on the first culprit");
  const conflict = composeReverts(repo.git, over, [first], () => "take out\n");
  assert.deepEqual(conflict, { conflict: `the revert of ${first.slice(0, 12)} does not apply to ${over.slice(0, 12)}`, culprit: first, mergeConflict: true });
});

test("a landing span takes out its members once and keeps newest-first order with other inverses", t => {
  const repo = repository(t);
  const base = repo.commit({ source: "good\n" }, "base");
  const older = repo.commit({ older: "older\n" }, "older culprit");
  const culprit = repo.commit({ source: "red\n" }, "culprit");
  const last = repo.commit({ source: "builds on red\n" }, "last commit of landing");
  const newer = repo.commit({ source: "newer\n" }, "newer culprit");
  const spans = new Map([[culprit, { parent: older, tip: last, commits: [culprit, last] }]]);
  const result = composeReverts(repo.git, newer, [older, culprit, last, newer],
    (_culprit, commits) => commits.map(commit => `This reverts commit ${commit}.\n`).join(""), undefined, spans);
  assert.ok("commit" in result, JSON.stringify(result));
  assert.equal(repo.git.run(["diff", "--name-only", base, result.commit]), "");
  const inverses = firstParents(repo.git, newer, result.commit).map(commit => revertedBy(repo.git.run(["log", "-1", "--format=%B", commit])));
  assert.deepEqual(inverses, [[newer], [culprit, last], [older]]);
});

test("regenerated inventories cannot conflict with a single inverse or a landing span", t => {
  const repo = repository(t);
  const inventory = (value: string) => Object.fromEntries(inventories.map(path => [path, value + "\n"]));
  const parent = repo.commit({ source: "good\n", ...inventory("accepted") }, "base");
  const culprit = repo.commit({ source: "red\n" }, "culprit");
  const tip = repo.commit({ source: "uses red\n", ...inventory("first landing") }, "landing tip");
  const main = repo.commit(inventory("later landing"), "regenerate only");
  const span = { parent, tip, commits: [culprit, tip] };
  for (const [member, before, spans] of [[culprit, "good", new Map([[culprit, span]])], [tip, "red", undefined]] as const) {
    const made = composeReverts(repo.git, main, [member], () => "inverse", undefined, spans);
    assert.ok("commit" in made, JSON.stringify(made));
    assert.equal(repo.git.run(["show", `${made.commit}:source`]), before);
    for (const path of inventories) assert.equal(repo.git.run(["show", `${made.commit}:${path}`]), "later landing");
  }
});

test("a later landing editing the same source line still conflicts with a span", t => {
  const repo = repository(t);
  const parent = repo.commit({ source: "good\n" }, "base");
  const culprit = repo.commit({ source: "red\n" }, "culprit");
  const tip = repo.commit({ source: "uses red\n" }, "landing tip");
  const main = repo.commit({ source: "later edit\n" }, "another landing");
  const span = { parent, tip, commits: [culprit, tip] };
  assert.match((composeReverts(repo.git, main, [culprit], () => "inverse", undefined, new Map([[culprit, span]])) as { conflict: string }).conflict,
    /revert of landing span .* does not apply/);
});

test("merge-tree needs both a supported exit status and a tree object ID", t => {
  const { git, commit } = repository(t);
  commit({ source: "good\n" }, "base");
  const culprit = commit({ source: "red\n" }, "culprit");
  const run = git.try.bind(git);
  for (const fault of [
    { status: 128, stdout: "", stderr: "cannot write object" },
    { status: null, stdout: "", stderr: "", signal: "SIGTERM" },
    { status: 1, stdout: "no tree", stderr: "" },
  ]) {
    git.try = (args, input) => args[0] === "merge-tree" ? fault : run(args, input);
    assert.throws(() => composeReverts(git, culprit, [culprit], () => "inverse"), RevertExecutionError);
  }
});

// A memory census root as records/memory-census.test.ts builds it: two
// programs of the memory group, sharing one source.
const OBJECTS_CASE = 'import {value} from "../../common/shared.ts"; export function run(){return value}';
const CENSUS_FIXTURE: Record<string, string> = {
  "docs/foundations/memory.md": "## Rows\n### memory\n- `objects`\n- `event-state`\n",
  "tsconfig.fixtures.json": JSON.stringify({ compilerOptions: { target: "ESNext", module: "ESNext", moduleResolution: "bundler", noLib: true, types: [] } }),
  ...Object.fromEntries(["objects", "event-state"].map(name => [`benchmarks/cases/${name}/case.ts`, OBJECTS_CASE])),
  "benchmarks/common/shared.ts": "export const value=1",
  "compiler/core/src/hir/memory/census.rs": "producer",
  "tooling/records/memory-census.ts": "recipe",
};
const digest = (value: unknown) => createHash("sha256").update(JSON.stringify(value)).digest("hex");
function censusRow(root: string, name: string): string {
  const observation = { preparation: "preparation: backend=c provider=ReferenceCounting", sources: [], uncompiled_functions: 0,
    census: { schema: CENSUS_VERSION, failure: null, sites: [], by_home: [], by_reason: [] } };
  return JSON.stringify({ version: CENSUS_RECORD_VERSION, program: name, identity: censusIdentities(root, [name]).get(name)!,
    compiler_commit: "c".repeat(40), compiler_sha256: "a".repeat(64), observation_sha256: digest(observation), observation });
}

test("the pending-when-absent rule names its owners' directories and one case's record each", () => {
  assert.deepEqual(PENDING_WHEN_ABSENT_DIRECTORIES, [RECORDS, CENSUS_STORE]);
  assert.equal(CENSUS_STORE, "results/memory-census", "the census store the rule reads is the census owner's");
  for (const path of [censusRecord("objects"), recordPath("tests/programs/string-views"), recordPath("benchmarks/cases/objects")])
    assert.equal(pendingWhenAbsent(path), true, path);
  for (const path of [`${RECORDS}/_generator.json`, `${CENSUS_STORE}/Objects.json`, `${CENSUS_STORE}/nested/objects.json`,
    "tests/outcomes/objects/outcome.json", "results/typescript/c/cases.tsv", `${RECORDS}/tests/programs/a/b.json`])
    assert.equal(pendingWhenAbsent(path), false, path);
});

test("a revert leaves a census record its culprit deleted absent, so records lists it pending, not foreign", t => {
  const repo = repository(t);
  repo.commit(CENSUS_FIXTURE, "census sources");
  const record = censusRecord("objects");
  const parent = repo.commit({ [record]: censusRow(repo.dir, "objects") }, "record objects");
  const culprit = repo.commit({ [record]: null, "benchmarks/cases/objects/case.ts": 'export function run(){return 2}' }, "culprit: change objects, re-request its census");
  const main = repo.commit({ "tooling/records/memory-census.ts": "a later recipe" }, "later landing moves the census recipe");
  const made = composeReverts(repo.git, main, [culprit], () => "inverse");
  assert.ok("commit" in made, JSON.stringify(made));
  const files = repo.git.run(["ls-tree", "-r", "--name-only", made.commit]).split("\n");
  assert.ok(!files.includes(record), "the deleted record stays absent");
  assert.equal(repo.git.run(["show", `${made.commit}:benchmarks/cases/objects/case.ts`]), OBJECTS_CASE);
  assert.equal(repo.git.run(["show", `${made.commit}:tooling/records/memory-census.ts`]), "a later recipe");
  assert.equal(repo.git.run(["diff", "--name-only", parent, made.commit]), [record, "tooling/records/memory-census.ts"].join("\n"),
    "the revert's tree is main's with the culprit's diff reversed, less the record");

  repo.git.run(["checkout", "-q", "--detach", made.commit]);
  assert.deepEqual(censusInventory(repo.dir, { accepted: new Map() }), { pending: ["event-state", "objects"], refresh: [] });
  // The old inverse restored the record at the identity of its culprit's parent: foreign today.
  repo.git.run(["checkout", "-q", parent, "--", record]);
  assert.throws(() => censusInventory(repo.dir, { accepted: new Map() }), /foreign memory census source or recipe identity: objects/);
});

test("a revert restores what else its culprit deleted, and keeps a record main wrote again", t => {
  const repo = repository(t);
  const counts = recordPath("tests/programs/views"), census = censusRecord("objects"), outcome = "tests/outcomes/views/outcome.json";
  repo.commit({ source: "good\n", kept: "kept\n", [counts]: "{\"cases\":3}\n", [census]: "{}\n", [outcome]: "{\"category\":\"crash\"}\n" }, "base");
  const culprit = repo.commit({ source: "red\n", kept: null, [counts]: null, [census]: null, [outcome]: null }, "culprit");
  const main = repo.commit({ [census]: "{\"again\":true}\n" }, "records: census written again after landing");
  const made = composeReverts(repo.git, main, [culprit], () => "inverse");
  assert.ok("commit" in made, JSON.stringify(made));
  const show = (path: string) => repo.git.try(["show", `${made.commit}:${path}`]);
  assert.equal(show("source").stdout, "good\n");
  assert.equal(show("kept").stdout, "kept\n", "control: a deleted non-record file is restored");
  assert.equal(show(outcome).stdout, "{\"category\":\"crash\"}\n", "control: an outcomes record is a ratchet and is restored");
  assert.notEqual(show(counts).status, 0, "a deleted oracle count stays absent");
  assert.equal(show(census).stdout, "{\"again\":true}\n", "a record main wrote again stays main's, without a conflict");
  const verified = revertTree(repo.git, main, { parent: repo.git.firstParent(culprit)!, tip: culprit });
  assert.deepEqual(verified, { tree: repo.git.run(["rev-parse", `${made.commit}^{tree}`]), conflict: false }, "verification reads the same tree");
});
