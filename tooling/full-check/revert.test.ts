import assert from "node:assert/strict";
import { readdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import {test} from "node:test";
import { liveQueueEffects, Queue, readLandedSpan } from "../landing/queue.ts";
import { recordedRevertSpan, revertedBy } from "./git.ts";
import { repository } from "./repository-fixture.ts";
import {issueComment, makeRevert, revertMessage, standDownComment, standDownLine, type Finding} from "./revert.ts";

const finding: Finding = {
  part: "core", culprit: "bad-commit", subject: "breaks tests", steps: ["tests"],
  run: "/runs/red", tip: "tip-commit", good: "good-commit", candidates: 3,
  probes: ["/runs/probe"], main: {commit: "main-commit", through: "main-commit", run: "/runs/main"},
};
const previousRevert = `Revert "breaks tests"

This reverts commit bad-commit.

The full check's core run was red at tip-commit in
tests (run /runs/red). Among the 3
commit(s) since the last green core run at good-commit, the culprit
search found bad-commit to be the first red one.
Probes: /runs/probe.
Newest main remained red at main-commit (probe /runs/main),
valid through main-commit by the owed rules.

Full-check-step: tests
Full-check-run: /runs/red
`;
const previousIssue = `The full check found that bad-commit ("breaks tests") turned tests red in its core run at tip-commit.

- The logs: \`/runs/red/tests.log\`.
- The culprit search chose it among the 3 commit(s) since the last green core run at good-commit, measured in \`/runs/probe\`.
- Newest main was still red at main-commit (probe \`/runs/main\`), valid through main-commit by the owed rules.
- Its revert, rev-commit, is queued first in the landing check.

The task is open again: land it again with a fix.
`;

function landingHistory(t: Parameters<typeof repository>[0]) {
  const repo = repository(t), home = join(repo.root, "landing");
  const base = repo.commit({ source: "good\n" }, "base");
  const first = repo.commit({ source: "good after first commit\n" }, "first commit");
  const culprit = repo.commit({ source: "red\n" }, "middle culprit");
  const last = repo.commit({ source: "builds on red\n" }, "last commit");
  const queue = new Queue(home), readSpan = (sha: string) => readLandedSpan(sha, home);
  const record = (start: string, tip: string, commits: string[]) =>
    queue.answer(queue.submit(tip), { state: "landed", message: "landed", base: start, tip, commits });
  const make = (main: string) => makeRevert(repo.git, main, { ...finding, culprit, good: base }, readSpan);
  return { repo, home, base, first, culprit, last, record, make };
}

test("a conflicting middle culprit reverts its landing suffix and keeps other landings", t => {
  const { repo, base, first, culprit, last, record, make } = landingHistory(t);
  record(base, last, [first, culprit, last]);
  const main = repo.commit({ later: "unrelated\n" }, "next landing");
  record(last, main, [main]);
  const made = make(main);
  assert.ok("commit" in made, JSON.stringify(made));
  assert.deepEqual(made.span, [culprit, last]);
  assert.equal(repo.git.commit(`${made.commit}^1`), main);
  assert.equal(repo.git.run(["show", `${made.commit}:source`]), "good after first commit");
  assert.equal(repo.git.run(["show", `${made.commit}:later`]), "unrelated");
  const message = repo.git.run(["log", "-1", "--format=%B", made.commit]);
  assert.match(message, /^Revert landing span starting at/);
  assert.deepEqual(revertedBy(message), [culprit, last]);
  assert.deepEqual(recordedRevertSpan(message), { parent: first, tip: last, commits: [culprit, last] });
  const comment = issueComment({ ...finding, culprit }, made.commit, undefined, main, made.span);
  assert.ok(comment.includes(`landing span \`${culprit.slice(0, 12)}\`, \`${last.slice(0, 12)}\``));
  assert.match(comment, /The task is open again: land it again with a fix/);
});

test("a clean single-commit inverse never widens to the landing span", t => {
  const { repo, first, culprit } = landingHistory(t);
  const made = makeRevert(repo.git, culprit, { ...finding, culprit }, () => assert.fail("landed span read on a clean inverse"));
  assert.ok("commit" in made);
  assert.equal(made.span, undefined);
  assert.equal(repo.git.run(["diff", "--name-only", first, made.commit]), "");
});

test("an already-on-main receipt owns no commit and leaves the original span applicable", t => {
  const { home, base, first, culprit, last, record, make } = landingHistory(t);
  record(last, last, []);
  assert.equal(readLandedSpan(last, home), undefined);
  record(base, last, [first, culprit, last]);
  assert.deepEqual(readLandedSpan(culprit, home), [culprit, last]);
  const made = make(last);
  assert.ok("commit" in made, JSON.stringify(made));
  assert.deepEqual(made.span, [culprit, last]);
});

test("an unrelated landing on the same lines stays fix-forward, including a receipt crossing its boundary", t => {
  const { repo, base, first, culprit, last, record, make } = landingHistory(t);
  record(base, last, [first, culprit, last]);
  const main = repo.commit({ source: "another landing edit\n" }, "next landing");
  record(last, main, [main]);
  const made = make(main);
  assert.ok("conflict" in made);
  assert.match(made.conflict, /revert of landing span .* does not apply/);
  assert.match(issueComment({ ...finding, culprit }, null, made.conflict), /fix it forward/);

  const crossing = makeRevert(repo.git, main, { ...finding, culprit }, () => [culprit, main]);
  assert.ok("conflict" in crossing, "a receipt with a gap cannot widen the inverse");
  record(base, main, [first, culprit, last, main]);
  assert.ok("conflict" in make(main), "a receipt overlapping another successful landing cannot widen the inverse");
});

test("a receipt read during a partial write counts as missing and the reader leaves the queue alone", t => {
  const { home, base, first, culprit, last, make } = landingHistory(t);
  const writer = new Queue(home, {
    ...liveQueueEffects,
    record(path, value, lock) {
      if (path.startsWith(join(home, "results") + "/")) {
        writeFileSync(path, "{");
        const files = readdirSync(home, { recursive: true });
        assert.equal(readLandedSpan(culprit, home), undefined);
        assert.ok("conflict" in make(last));
        assert.deepEqual(readdirSync(home, { recursive: true }), files);
        writeFileSync(path, JSON.stringify(value));
      } else liveQueueEffects.record(path, value, lock);
    },
  });
  const entry = writer.submit(last);
  writer.answer(entry, { state: "landed", message: "landed", base, tip: last, commits: [first, culprit, last] });
  assert.deepEqual(readLandedSpan(culprit, home), [culprit, last]);
  assert.ok("commit" in make(last));
});

test("an existing finding without a note retains its exact revert and issue text", () => {
  assert.equal(revertMessage(finding), previousRevert);
  assert.equal(issueComment(finding, "rev-commit"), previousIssue);
});

test("one search-owned finding note reaches both revert and issue text unchanged", () => {
  const note = "no failure identity for tests: range not extended", withNote = {...finding, note};
  assert.equal(revertMessage(withNote), previousRevert.replace("Newest main remained red", note + "\nNewest main remained red"));
  assert.equal(issueComment(withNote, "rev-commit"), previousIssue.replace("- Newest main was still red", "- " + note + "\n- Newest main was still red"));
});

test("a culprit whose revert does not apply is asked to be fixed forward, and told the wait it ends", () => {
  const text = issueComment(finding, null, "the revert of bad-commit does not apply to main-commit");
  assert.match(text, /- Its revert does not apply on main \(the revert of bad-commit does not apply to main-commit\), so it is not reverted: fix it forward\./);
  assert.match(text, /Until a commit naming this issue lands after main-commit, the full check awaits that fix on tests/);
  assert.match(text, /The task is open again: fix it forward\.\n$/);
  assert.doesNotMatch(text, /revert it by hand/);
});

test("a queued revert that stops applying on main is withdrawn, and its culprit asked to be fixed forward", () => {
  const d = { part: "core" as const, culprit: "bad-commit", subject: "breaks tests", steps: ["tests"], revert: "rev-commit", main: "main-commit", why: "the revert of bad-commit does not apply to main-commit" };
  assert.match(standDownComment(d), /^The full check's revert rev-commit of bad-commit \("breaks tests"\), which turned tests red in its core run, no longer applies on main main-commit \(the revert of bad-commit does not apply to main-commit\): it is withdrawn\./);
  assert.match(standDownComment(d), /Until a commit naming this issue lands after main-commit, the full check awaits that fix on tests/);
  assert.match(standDownLine(d), /^- Fix bad-commit \("breaks tests"\) forward: .*its revert rev-commit no longer applies on main main-commit/);
});

test("a revert on a main that moved past the pin names the proof, each landing's reach and the deciding recheck", () => {
  const moved: Finding = {...finding, steps: ["tests", "integrity"], moved: {
    pin: "main-commit", check: "check-commit", steps: ["tests", "integrity"],
    pair: {red: {commit: "bad-commit", run: "/runs/red-proof"}, green: {commit: "parent-sha", run: ""}},
    recheck: {steps: ["tests"], run: "/runs/recheck", outcome: "tests red"},
    commits: [{commit: "docs-commit", reached: [], owed: ["docs"]}, {commit: "check-commit", reached: ["tests"], owed: null}],
  }};
  const message = revertMessage(moved, "later-commit");
  assert.ok(message.includes([
    "Main moved past the pin main-commit to check-commit during the search. The proof stands: red at bad-commit (probe /runs/red-proof), green at its parent parent-sha (this search's earlier probes).",
    "The failed steps those landings may reach, tests, were checked again at check-commit (probe /runs/recheck): tests red.",
    "docs-commit reaches none of tests, integrity: the owed rules reach docs.",
    "check-commit has an unknown reach, so it may reach tests: decided by the recheck (probe /runs/recheck).",
    "Main moved on to later-commit after check-commit: the next full check run judges those commits.",
    "Revert composed on main at later-commit.",
  ].join("\n")), message);
  assert.ok(issueComment(moved, "rev-commit", undefined, "later-commit").includes("- docs-commit reaches none of tests, integrity: the owed rules reach docs.\n- check-commit has an unknown reach, so it may reach tests: decided by the recheck (probe `/runs/recheck`)."));
  const { commits: _, ...unrelated } = moved.moved!;
  assert.match(revertMessage({...moved, moved: unrelated}, "check-commit"), /\ncheck-commit does not descend from the pin, so every failed step was checked again\.\n/);
});
