// node --test tooling/full-check/git.test.ts
//
// Ranges along first parents, the reverts a range holds, and a commit with
// culprits reverted made in the object store alone.
import assert from "node:assert/strict";
import { test } from "node:test";
import { inventories } from "../landing/git.ts";
import { composeReverts, firstParents, RevertExecutionError, revertedBy, revertsIn } from "./git.ts";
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
