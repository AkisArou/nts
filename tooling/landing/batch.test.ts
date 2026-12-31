// Several changes landing together, over real git: a scratch repository, the
// queue's own files on disk, and the service's drain. Only the steps are the
// fixture's: a check reads the prepared landing tree and answers from the
// files in it, so what it says of a combination is what that tree holds.
import assert from "node:assert/strict";
import { copyFileSync, cpSync, existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { basename, dirname, join } from "node:path";
import { test, type TestContext } from "node:test";
import { landedTimes } from "../full-check/queue.ts";
import { chooseJdk } from "../gate/jdk.ts";
import { fileInput } from "../gate/reader-inputs/main.ts";
import { spawnTest, waitFor } from "../gate/test-wait.ts";
import { Git as FullCheckGit, matchesLandedRevertSpan, revertTree } from "../full-check/git.ts";
import { failedStep, firstRedPrefix, rerunSteps, rerunVerdict, type Rerun } from "./attribution.ts";
import { advanceMain, changedPaths, commitMessage, deleteBranch, hasCommit, inventoryCommit, INVENTORY_PATHS, isAncestor, landingReplay, pushedMain, pushMain, revParse, RUNTIME_JAR, treeOf } from "./git.ts";
import { liveQueueEffects, Queue, readLandedSpan, type Entry, type Result } from "./queue.ts";
import type { Ran, RunOptions, StepResult } from "./run.ts";
import { scratchRepo } from "./scratch-repo.ts";
import type { Selection } from "./selection.ts";
import { drain, prepareTree, TOGETHER, type Config, type Selected, type ServiceEffects } from "./service.ts";
import { describeLandingStatus, statusText } from "./status.ts";
import { createWithdrawalWatch, type WithdrawalWatch } from "./withdrawal-watch.ts";

const START = Date.UTC(2026, 0, 1);
const STEPS = ["build", "tests", "rustfmt"];
/** The parts of a selection the service reads. */
const selection = (steps: readonly string[]) => ({ landing: steps.map(step => ({ step })), deferred: [], estimate: { seconds: 10 } }) as unknown as Selection;
const choice = (steps: readonly string[]): Selected => ({ selection: selection(steps), kind: "other" });

type Check = { commit: string; steps: string[]; files: string[] };

function service(t: TestContext) {
  const repo = scratchRepo(t, "landing-batch"), git = { root: repo.root, env: repo.env };
  let now = START;
  const stamp = () => new Date(now += 1000).toISOString();
  const home = join(repo.dir, "landing"), tree = join(repo.dir, "landing-tree");
  const open = (at = home) => new Queue(at, { ...liveQueueEffects, now: stamp });
  const checks: Check[] = [], selects: { tip: string; paths: string[] }[] = [], logs: string[] = [], pushes: string[] = [];
  const watches: WithdrawalWatch[] = [], released: string[] = [];
  t.after(() => { for (const watch of watches) watch.close(); });
  const has = (path: string) => existsSync(join(tree, path));
  // What the fixture's checks refuse: `RED-<step>` is red wherever it is, and two halves are red only together.
  const red = { by: (step: string): boolean => has(`RED-${step}`) || step === "tests" && has("half/left") && has("half/right") };
  const main = () => repo.git(["rev-parse", "refs/heads/main"]);
  const effects: ServiceEffects = {
    git: {
      revParse, isAncestor, hasCommit, replay: landingReplay, changedPaths, treeOf, advance: advanceMain, pushed: pushedMain, deleteBranch,
      push(git, remote) { pushes.push(main()); return pushMain(git, remote); },
      commits: (_config, base, tip) => repo.git(["rev-list", "--reverse", `${base}..${tip}`]).split("\n").filter(Boolean),
    },
    queue: open, lock: () => ({ release() {} }),
    disk: () => ({ read: () => ({ reclamation: null, reading: { admitted: true, path: tree, anchor: "/", mount: "/", device: "test", freeBytes: 2, floorBytes: 1, lowBytes: 1, highBytes: 1 } }) }),
    wallNow: () => now += 1000,
    waitForDisk: async () => assert.fail("this disk is never below its floor"),
    closeRecovered: async () => {}, recordCosts: () => {}, verdict: () => undefined, prune: () => [], slices: () => [], landingProtection: () => 0,
  };
  const config: Config = {
    home, root: repo.root, remote: "origin", tree, target: join(repo.dir, "target"), env: repo.env, effects, together: TOGETHER,
    pool: {
      release(branch) { released.push(branch); return { tree: null, state: "none" }; },
      migratePresence: () => ({ migrated: [], detachWaiting: [] }), cleanupLocalBranch: (_branch, _sha, remove) => remove(),
      capacity: { paced: () => assert.fail("the fixture supplies the disk") },
    },
    select(_base, tip, paths) { selects.push({ tip, paths }); return choice(STEPS); },
    prepare: tip => prepareTree(repo.root, tree, tip, repo.env),
    async runSteps(options) { return check(options); },
    watchWithdrawals(queue, failed) { const watch = createWithdrawalWatch(queue, failed); watches.push(watch); return watch; },
    log: line => { logs.push(line); },
  };
  /** Run a check's steps on the tree in place, stopping at the first red one. */
  function check(options: RunOptions): Ran {
    assert.equal(repo.git(["rev-parse", "HEAD"], tree), options.commit, "the check sees the tree it was asked for");
    checks.push({ commit: options.commit, steps: [...options.steps], files: repo.git(["ls-tree", "-r", "--name-only", options.commit]).split("\n") });
    const failed = options.steps.findIndex(step => red.by(step));
    const steps = options.steps.slice(0, failed < 0 ? undefined : failed + 1).map((name, at): StepResult => ({ name, verdict: at === failed ? "FAIL" : "PASS", cpu: 5, wall: 1 }));
    return { state: failed < 0 ? "green" : "red", message: failed < 0 ? "green" : `${options.steps[failed]} FAIL; logs ${options.run}`, run: options.run, wall_s: 2, pending: [], refresh: [], steps };
  }
  const task = (branch: string, edits: Readonly<Record<string, string | null>>, from = "main") => {
    const at = join(repo.dir, "trees", branch);
    repo.git(["worktree", "add", "-q", "-b", branch, at, from]);
    const sha = repo.commit(edits, `task ${branch}`, at);
    repo.git(["push", "-q", "origin", branch], at);
    // The pool lets go of a landed task's tree; the branch can then be deleted.
    repo.git(["checkout", "-q", "--detach"], at);
    return sha;
  };
  const queue = open();
  const submit = (branch: string, edits: Readonly<Record<string, string | null>>, options: Parameters<Queue["submit"]>[1] = {}): Entry =>
    queue.submit(task(branch, edits), { branch, ...options });
  const answer = (entry: Entry): Result => queue.result(entry.id) ?? assert.fail(`${entry.branch} has no answer`);
  const states = (...entries: Entry[]) => entries.map(entry => queue.result(entry.id)?.state ?? "none");
  const status = () => describeLandingStatus(queue, 42, now, name => repo.git(["rev-parse", name]));
  return { repo, git, home, tree, queue, open, config, effects, checks, selects, logs, pushes, released, red, check, main, task, submit, answer, states, status };
}
type Service = ReturnType<typeof service>;
const branches = (f: Service) => ({ here: f.repo.git(["branch", "--format=%(refname:short)"]).split("\n").filter(name => name !== "main" && !name.startsWith("(")),
  origin: f.repo.git(["ls-remote", "--heads", "origin"]).split("\n").map(line => line.split("refs/heads/")[1]!).filter(name => name !== "main") });

test("changes waiting together land in one check, each with its own range, answer, issue and branch", async t => {
  const f = service(t), base = f.main();
  const a = f.submit("101-a", { "src/a.txt": "a\n" }), b = f.submit("102-b", { "src/b.txt": "b\n" }), c = f.submit("103-c", { "docs/c.md": "c\n" });
  const drained = await drain(f.config);
  assert.deepEqual(drained.answered.map(one => [one.id, one.state]), [[a.id, "landed"], [b.id, "landed"], [c.id, "landed"]]);
  const [ra, rb, rc] = [f.answer(a), f.answer(b), f.answer(c)];
  assert.deepEqual([ra.base, rb.base, rc.base], [base, ra.tip, rb.tip], "each range starts where the one before it ends");
  assert.equal(rc.tip, f.main());
  assert.deepEqual([ra, rb, rc].map(one => one.commits), [[ra.tip], [rb.tip], [rc.tip]]);
  assert.deepEqual([ra, rb, rc].map(one => one.batch), Array(3).fill([a.id, b.id, c.id]));
  assert.deepEqual([ra, rb, rc].map(one => commitMessage(f.git, one.tip!).trim().split("\n").at(-1)), ["Fixes #101", "Fixes #102", "Fixes #103"], "each closes its own issue");
  assert.deepEqual(f.checks.map(one => one.commit), [rc.tip], "one check, of the whole stack");
  assert.deepEqual(f.selects, [{ tip: rc.tip, paths: ["docs/c.md", "src/a.txt", "src/b.txt"] }], "selected for what all of them change");
  assert.deepEqual(f.pushes, [rc.tip], "main moves and is pushed once");
  assert.equal(f.repo.git(["rev-parse", "main"], f.repo.origin), rc.tip);
  assert.deepEqual(branches(f), { here: [], origin: [] });
  assert.deepEqual(f.released, ["101-a", "102-b", "103-c"], "each task's tree is given back");
  assert.match(rb.message, /^LANDED [0-9a-f]{12} as [0-9a-f]{12}: main is [0-9a-f]{12}; 2 of 3 changes landed together; pushed to origin$/);
});

test("a change submitted for an issue closes that one and not its branch's, through a hold and a retry", async t => {
  const f = service(t), run = f.config.runSteps;
  const naming = (branch: string, message: string, options: Parameters<Queue["submit"]>[1] = {}) => {
    f.task(branch, { [`src/${branch}.txt`]: "one\n" });
    return f.queue.submit(f.repo.commit({ [`src/${branch}.txt`]: "two\n" }, message, join(f.repo.dir, "trees", branch)), { branch, ...options });
  };
  // The control differs from the first only in what it was submitted with.
  const named = naming("900-a", "names another\n\nFixes #901", { issue: 901 }), control = naming("910-b", "names another\n\nFixes #911");
  const silent = naming("920-c", "names none", { issue: 921 });
  f.config.runSteps = async options => ({ ...await run(options), state: "held", message: "memory ran out twice" });
  await drain(f.config);
  assert.deepEqual(f.states(named, control, silent), ["held", "held", "held"]);
  f.config.runSteps = run;
  for (const entry of [silent, control, named]) f.queue.retry(entry.id);
  await drain(f.config);
  assert.deepEqual(f.states(named, control, silent), ["landed", "landed", "landed"]);
  const closing = (entry: Entry) => commitMessage(f.git, f.answer(entry).tip!).split("\n").filter(line => line.startsWith("Fixes "));
  assert.deepEqual(closing(named), ["Fixes #901"], "the branch's issue 900 stays open");
  assert.deepEqual(closing(control), ["Fixes #911", "Fixes #910"], "without one it is the branch's");
  assert.deepEqual(closing(silent), ["Fixes #921"]);
  const recent = new Map(f.status().recent.map(one => [one.id, one.issue]));
  assert.deepEqual([named, control, silent].map(entry => recent.get(entry.id)), [901, 910, 921]);
});

test("the full check still finds, times and reverts one change of a landing", async t => {
  const f = service(t);
  const two = f.task("102-b", { "src/b.txt": "b\n" }), at = join(f.repo.dir, "trees", "102-b");
  const second = f.repo.commit({ "src/b2.txt": "b2\n" }, "more of b", at);
  assert.notEqual(second, two);
  const a = f.submit("101-a", { "src/a.txt": "a\n" });
  const b = f.queue.submit(second, { branch: null }), c = f.submit("103-c", { "src/c.txt": "c\n" });
  await drain(f.config);
  const rb = f.answer(b), git = new FullCheckGit(f.repo.root, f.repo.env);
  assert.equal(rb.commits!.length, 2);
  assert.deepEqual(readLandedSpan(rb.commits![0]!, f.home), rb.commits, "a red commit's change is its own commits, not the landing's");
  assert.equal(readLandedSpan(f.answer(a).tip!, f.home), undefined, "a change of one commit has no longer span");
  assert.ok(matchesLandedRevertSpan(git, f.main(), { parent: rb.base!, tip: rb.tip!, commits: rb.commits! }, readLandedSpan(rb.commits![0]!, f.home)));
  const reverted = revertTree(git, f.main(), { parent: rb.base!, tip: rb.tip! });
  assert.equal(reverted.conflict, false);
  assert.deepEqual(f.repo.git(["ls-tree", "--name-only", `${reverted.tree}:src`]).split("\n"), ["a.txt", "c.txt"], "the others stay");
  const times = landedTimes(f.home);
  assert.deepEqual([...times.keys()].sort(), [a, b, c].flatMap(entry => f.answer(entry).commits!).sort(), "every commit has a landing time");
});

test("a landing takes at most its cap, in queue order", async t => {
  const f = service(t);
  const entries = ["a", "b", "c", "d", "e"].map((name, at) => f.submit(`10${at}-${name}`, { [`src/${name}.txt`]: `${name}\n` }));
  await drain(f.config);
  assert.deepEqual(f.states(...entries), Array(5).fill("landed"));
  assert.equal(TOGETHER, 4);
  assert.deepEqual(entries.map(entry => f.answer(entry).batch?.length), [4, 4, 4, 4, undefined]);
  assert.equal(f.checks.length, 2);
});

test("a red caused by the second of three refuses only it; the others land after a whole check of their own", async t => {
  const f = service(t), base = f.main();
  const a = f.submit("101-a", { "src/a.txt": "a\n" }), b = f.submit("102-b", { "RED-tests": "x\n" }), c = f.submit("103-c", { "src/c.txt": "c\n" });
  await drain(f.config);
  assert.deepEqual(f.states(a, b, c), ["landed", "refused", "landed"]);
  const rb = f.answer(b);
  assert.match(rb.message, /^red: tests FAIL; logs .*; by itself on main [0-9a-f]{12}, after 3 changes together were red in /);
  assert.equal(rb.base, base);
  const refusal = f.checks.find(check => rb.tip === check.commit)!;
  assert.deepEqual(refusal.files.filter(path => path.startsWith("src/")), [], "the check that refused it held no other change");
  const whole = f.checks.at(-1)!;
  assert.deepEqual([whole.commit, whole.steps], [f.main(), STEPS], "what landed was checked as it landed, with every step");
  assert.ok(!whole.files.includes("RED-tests"));
  for (const check of f.checks.slice(1, -1)) assert.deepEqual(check.steps, ["build", "tests"], "attribution runs the failed step and what it needs");
  assert.deepEqual([f.answer(a).batch, f.answer(c).batch], [[a.id, c.id], [a.id, c.id]]);
  assert.equal(f.queue.waiting().length, 0);
  assert.ok(branches(f).origin.includes("102-b"), "a refused task keeps its branch");
});

test("each place in a landing of four can be found at fault", async t => {
  for (const at of [0, 1, 2, 3]) await t.test(`change ${at + 1}`, async t => {
    const f = service(t);
    const entries = [0, 1, 2, 3].map(n => f.submit(`10${n}-x`, { [`src/${n}.txt`]: "x\n", ...(n === at ? { "RED-tests": "x\n" } : {}) }));
    await drain(f.config);
    assert.deepEqual(f.states(...entries), [0, 1, 2, 3].map(n => n === at ? "refused" : "landed"));
    assert.ok(f.checks.length <= 5, `the whole, at most two prefixes, the change alone, the rest: ${f.checks.length}`);
  });
});

test("a red two changes make together refuses neither: they land one at a time, and the second then fails on main itself", async t => {
  const f = service(t);
  const a = f.submit("101-a", { "half/left": "x\n" }), b = f.submit("102-b", { "src/b.txt": "b\n" }), c = f.submit("103-c", { "half/right": "x\n" }), d = f.submit("104-d", { "src/d.txt": "d\n" });
  await drain(f.config);
  assert.deepEqual(f.states(a, b, c, d), ["landed", "landed", "refused", "landed"]);
  assert.deepEqual([a, b, c, d].map(entry => f.answer(entry).batch), Array(4).fill(undefined), "every one had a check to itself");
  assert.ok(f.logs.some(line => /to land one at a time: tests was red on 4 changes together, and no one change is at fault: tests is not red on [0-9a-f]{12} by itself/.test(line)), f.logs.join("\n"));
  assert.ok(!existsSync(join(f.repo.root, "half/right")));
});

test("a red that does not come back refuses nobody", async t => {
  const f = service(t), run = f.config.runSteps;
  let first = true;
  f.config.runSteps = async options => { f.red.by = () => first; const ran = await run(options); first = false; return ran; };
  const a = f.submit("101-a", { "src/a.txt": "a\n" }), b = f.submit("102-b", { "src/b.txt": "b\n" });
  await drain(f.config);
  assert.deepEqual(f.states(a, b), ["landed", "landed"]);
  assert.deepEqual([f.answer(a).batch, f.answer(b).batch], [undefined, undefined]);
});

test("a rerun that cannot finish refuses nobody", async t => {
  const f = service(t), run = f.config.runSteps;
  f.config.runSteps = async options => {
    const ran = await run(options);
    return basename(options.run).startsWith("culprit-") ? { ...ran, state: "held", message: "out of memory", steps: [] } : ran;
  };
  const a = f.submit("101-a", { "src/a.txt": "a\n" }), b = f.submit("102-b", { "RED-tests": "x\n" });
  await drain(f.config);
  assert.deepEqual(f.states(a, b), ["landed", "refused"]);
  assert.equal(f.answer(b).batch, undefined, "its own landing refused it");
  assert.ok(f.logs.some(line => line.includes("a rerun of tests did not finish")), f.logs.join("\n"));
});

test("a conflict with main is refused, naming the files; one with a change ahead waits for the next landing", async t => {
  const f = service(t);
  const stale = f.submit("101-stale", { "README.md": "theirs\n" });
  const red = f.submit("102-red", { "docs/workflow.md": "red\n", "RED-tests": "x\n" });
  const after = f.submit("103-after", { "docs/workflow.md": "after\n" });
  const last = f.submit("104-last", { "src/last.txt": "x\n" });
  f.repo.commit({ "README.md": "ours\n" }, "main moves");
  const waiting: string[][] = [], run = f.config.runSteps;
  f.config.runSteps = async options => { waiting.push(f.queue.waiting().map(entry => entry.id)); return run(options); };
  await drain(f.config);
  assert.equal(f.answer(stale).state, "refused");
  assert.match(f.answer(stale).message, /README\.md/);
  assert.deepEqual(waiting[0], [after.id, last.id], "the one that conflicts only with the change ahead keeps its place, and nothing passes it");
  assert.equal(f.answer(red).state, "refused");
  assert.deepEqual(f.states(after, last), ["landed", "landed"], "with the change ahead refused, it rebases");
  assert.ok(f.logs.some(line => /back in the queue: [0-9a-f]{12} waits for the next landing: on the changes ahead of it, .*docs\/workflow\.md/.test(line)), f.logs.join("\n"));
});

test("a check covers what a change ahead touched, though a later one undoes it", async t => {
  const f = service(t);
  const one = f.submit("101-one", { "src/kept.txt": "x\n", "docs/workflow.md": "new\n" });
  const at = join(f.repo.dir, "trees", "102-undo");
  f.repo.git(["worktree", "add", "-q", "-b", "102-undo", at, one.sha]);
  // Submitted from a stack of its own, it carries both commits: the net change of the two is only src/.
  const undo = f.queue.submit(f.repo.commit({ "docs/workflow.md": "how we work\n" }, "undo", at), { branch: null });
  await drain(f.config);
  assert.deepEqual(f.states(one, undo), ["landed", "landed"]);
  assert.deepEqual(f.answer(one).batch, [one.id, undo.id]);
  assert.deepEqual(changedPaths(f.git, f.answer(one).base!, f.main()), ["src/kept.txt"], "the net change");
  assert.deepEqual(f.selects.map(({ paths }) => paths), [["docs/workflow.md", "src/kept.txt"]], "both changes' paths");
});

test("a change that lands alone shares neither side's check and keeps its turn", async t => {
  const f = service(t);
  const a = f.submit("101-a", { "src/a.txt": "a\n" }), b = f.submit("102-b", { "src/b.txt": "b\n" });
  const big = f.submit("103-big", { "src/big.txt": "x\n" }, { alone: "its submitter asked" });
  const c = f.submit("104-c", { "src/c.txt": "c\n" }), d = f.submit("105-d", { "src/d.txt": "d\n" });
  const revert = f.submit("106-revert", { "src/r.txt": "r\n" }, { by: "full-check", first: true });
  const text = statusText(f.status());
  assert.match(text, /^ {2}4\. \S+ 103-big by agent, alone: its submitter asked$/m);
  const drained = await drain(f.config);
  assert.deepEqual(drained.answered.map(one => one.id), [revert, a, b, big, c, d].map(entry => entry.id), "queue order, a revert first");
  assert.deepEqual([revert, a, b, big, c, d].map(entry => f.answer(entry).batch?.length), [undefined, 2, 2, undefined, 2, 2]);
});

test("one change waiting goes at once, by itself", async t => {
  const f = service(t), a = f.submit("101-a", { "src/a.txt": "a\n" });
  await drain(f.config);
  assert.deepEqual([f.answer(a).state, f.answer(a).batch], ["landed", undefined]);
});

test("withdrawing a change of a running check stops it, and the others are checked again without it", async t => {
  const f = service(t), run = f.config.runSteps;
  const a = f.submit("101-a", { "src/a.txt": "a\n" }), b = f.submit("102-b", { "src/b.txt": "b\n" }), c = f.submit("103-c", { "src/c.txt": "c\n" });
  let first = true;
  f.config.runSteps = async options => {
    if (!first) return run(options);
    first = false;
    assert.equal(f.queue.withdraw(b.id), "requested");
    await waitFor("the withdrawal to stop the check", () => options.signal!.aborted);
    assert.deepEqual(f.states(a, b, c), ["none", "none", "none"], "nothing is answered before the run has drained");
    return { ...await run(options), state: "cancelled", message: "cancelled" };
  };
  await drain(f.config);
  assert.deepEqual(f.states(a, b, c), ["landed", "withdrawn", "landed"]);
  assert.deepEqual(f.answer(a).batch, [a.id, c.id]);
  assert.ok(!f.checks.at(-1)!.files.includes("src/b.txt"));
  assert.equal(f.queue.withdrawRequested(b.id), false);
});

test("a withdrawal that arrives as a green check ends stops the whole publication", async t => {
  const f = service(t), run = f.config.runSteps, base = f.main();
  const a = f.submit("101-a", { "src/a.txt": "a\n" }), b = f.submit("102-b", { "src/b.txt": "b\n" });
  let first = true;
  f.effects.verdict = () => { if (first) { first = false; assert.equal(f.main(), base); assert.equal(f.queue.withdraw(b.id), "requested"); } return undefined; };
  f.config.runSteps = run;
  await drain(f.config);
  assert.deepEqual(f.states(a, b), ["landed", "withdrawn"]);
  assert.equal(f.checks.length, 2, "what was green together was not what could land");
  assert.deepEqual(f.repo.git(["ls-tree", "--name-only", "main:src"]).split("\n"), ["a.txt"]);
});

test("a withdrawal while the change at fault is sought ends the search", async t => {
  const f = service(t), run = f.config.runSteps;
  const a = f.submit("101-a", { "RED-tests": "x\n" }), b = f.submit("102-b", { "src/b.txt": "b\n" });
  f.config.runSteps = async options => {
    if (f.checks.length !== 1) return run(options);
    f.queue.withdraw(a.id);
    await waitFor("the withdrawal to stop the check", () => options.signal!.aborted);
    return { ...await run(options), state: "cancelled", message: "cancelled" };
  };
  await drain(f.config);
  assert.deepEqual(f.states(a, b), ["withdrawn", "landed"]);
});

test("a held check holds every change of it, and each is retried by itself", async t => {
  const f = service(t), run = f.config.runSteps;
  f.config.runSteps = async options => ({ ...await run(options), state: "held", message: "memory ran out twice" });
  const a = f.submit("101-a", { "src/a.txt": "a\n" }), b = f.submit("102-b", { "src/b.txt": "b\n" });
  await drain(f.config);
  assert.deepEqual(f.states(a, b), ["held", "held"]);
  assert.match(f.answer(b).message, /^held: memory ran out twice$/);
  assert.deepEqual(f.queue.held().map(entry => entry.id).sort(), [a.id, b.id].sort());
  assert.equal(f.queue.checking(), null);
  f.config.runSteps = run;
  f.queue.retry(b.id);
  await drain(f.config);
  assert.deepEqual(f.states(a, b), ["held", "landed"]);
});

test("a selection that refuses the stack lets each change answer for itself", async t => {
  const f = service(t), select = f.config.select;
  f.config.select = (base, tip, paths) => {
    if (paths.includes("src/bad.txt")) throw Error("no rule places src/bad.txt");
    return select(base, tip, paths);
  };
  const a = f.submit("101-a", { "src/a.txt": "a\n" }), bad = f.submit("102-bad", { "src/bad.txt": "x\n" });
  await drain(f.config);
  assert.deepEqual(f.states(a, bad), ["landed", "refused"]);
  assert.match(f.answer(bad).message, /no rule places src\/bad\.txt/);
});

/** Publish a regenerated inventory on top of every green check, as the service does with the real writer. */
function withInventories(f: Service): void {
  f.effects.inventories = {
    policy: async () => ({ baseline: {}, emit: true }), assert: () => {},
    publish: (git, candidate) => ({ candidate, tip: inventoryCommit(git, candidate, { [INVENTORY_PATHS["tooling-types"]]: "{}\n" }, "Regenerate landing inventories\n"), digest: "test" }),
  };
}

/** Drain until the first check starts, and leave it there: the service died. */
async function dieChecking(f: Service): Promise<void> {
  const run = f.config.runSteps;
  await new Promise<void>((died, failed) => {
    f.config.runSteps = () => { died(); return new Promise(() => {}); };
    drain(f.config).then(() => failed(Error(`the drain ended before a check started:\n${f.logs.join("\n")}`)), failed);
  });
  f.config.runSteps = run;
}

test("a service that dies in the middle of a check starts again with every change, in order", async t => {
  const f = service(t);
  const a = f.submit("101-a", { "src/a.txt": "a\n" }), b = f.submit("102-b", { "src/b.txt": "b\n" });
  await dieChecking(f);
  assert.deepEqual(f.open().members().map(member => member.id), [a.id, b.id]);
  const late = f.submit("103-late", { "src/late.txt": "x\n" });
  const drained = await drain(f.config);
  assert.deepEqual(drained.answered.map(one => [one.id, one.state]), [[a.id, "landed"], [b.id, "landed"], [late.id, "landed"]]);
  assert.deepEqual(f.answer(a).batch, [a.id, b.id, late.id]);
});

test("a withdrawal asked of a dead service's check is answered on restart, and the others are checked again", async t => {
  const f = service(t);
  const a = f.submit("101-a", { "src/a.txt": "a\n" }), b = f.submit("102-b", { "src/b.txt": "b\n" });
  await dieChecking(f);
  assert.equal(f.open().withdraw(a.sha), "requested");
  await drain(f.config);
  assert.deepEqual(f.states(a, b), ["withdrawn", "landed"]);
});

test("a service that dies between two answers finishes the rest, and answers nobody twice", async t => {
  const f = service(t), after = join(f.repo.dir, "after-crash"), commits = f.effects.git.commits;
  const entries = ["a", "b", "c"].map((name, at) => f.submit(`10${at}-${name}`, { [`src/${name}.txt`]: `${name}\n` }));
  let asked = 0;
  withInventories(f);
  // The disk as the second change's finish leaves it: main has moved, and the first is answered.
  f.effects.git.commits = (config, base, tip) => { if (++asked === 2) cpSync(f.home, after, { recursive: true }); return commits(config, base, tip); };
  await drain(f.config);
  const crashed = f.open(after), whole = entries.map(entry => f.answer(entry));
  assert.deepEqual(entries.map(entry => crashed.result(entry.id)?.state), ["landed", undefined, undefined]);
  const checked = f.checks.length, nonce = crashed.result(entries[0]!.id)!.answerNonce;
  const drained = await drain({ ...f.config, home: after });
  assert.deepEqual(drained.answered.map(one => one.id), entries.slice(1).map(entry => entry.id));
  assert.deepEqual(entries.map(entry => crashed.result(entry.id)).map(one => [one!.state, one!.base, one!.tip, one!.commits]),
    whole.map(one => ["landed", one.base, one.tip, one.commits]), "each keeps its own range");
  assert.equal(crashed.result(entries[0]!.id)!.answerNonce, nonce);
  assert.equal(f.checks.length, checked, "nothing is checked again");
});

test("records written before shared landings are read as they were", async t => {
  const f = service(t), base = f.main();
  const old = f.submit("101-old", { "src/old.txt": "x\n" }), next = f.submit("102-next", { "src/next.txt": "x\n" });
  // The service of before died after main moved to its one change.
  const [waiting] = f.queue.waiting();
  f.queue.take();
  f.repo.git(["merge", "-q", "--ff-only", old.sha]);
  writeFileSync(join(f.home, "checking.json"), JSON.stringify({ ...waiting, started_at: new Date(START).toISOString(), phase: "landing", base, tip: old.sha, run: "/runs/old" }));
  assert.deepEqual(f.queue.members().map(({ id, base, tip }) => ({ id, base, tip })), [{ id: old.id, base, tip: old.sha }]);
  const drained = await drain(f.config);
  assert.deepEqual(drained.answered.map(one => [one.id, one.state, one.base, one.tip]), [[old.id, "landed", base, old.sha], [next.id, "landed", old.sha, f.main()]]);
  assert.deepEqual(f.answer(old).commits, [old.sha]);
});

test("when main moves under a check, the same changes are stacked and checked again", async t => {
  const f = service(t), run = f.config.runSteps;
  f.config.runSteps = async options => { if (!f.checks.length) f.repo.commit({ "docs/moved.md": "x\n" }, "main moves"); return run(options); };
  const a = f.submit("101-a", { "src/a.txt": "a\n" }), b = f.submit("102-b", { "src/b.txt": "b\n" });
  await drain(f.config);
  assert.deepEqual(f.states(a, b), ["landed", "landed"]);
  assert.equal(f.checks.length, 2);
  assert.ok(f.checks[1]!.files.includes("docs/moved.md"));
  assert.deepEqual([f.checks[1]!.commit, f.answer(b).base], [f.main(), f.answer(a).tip]);
});

test("the regenerated inventory lands with the last change, inside its range", async t => {
  const f = service(t);
  withInventories(f);
  const a = f.submit("101-a", { "src/a.txt": "a\n" }), b = f.submit("102-b", { "src/b.txt": "b\n" });
  await drain(f.config);
  const [ra, rb] = [f.answer(a), f.answer(b)];
  assert.deepEqual([ra.state, rb.state, rb.base, rb.tip], ["landed", "landed", ra.tip, f.main()]);
  assert.deepEqual([ra.commits!.length, rb.commits!.length], [1, 2]);
  assert.equal(rb.commits![0], f.checks[0]!.commit, "the checked candidate");
  assert.deepEqual(readLandedSpan(rb.commits![0]!, f.home), rb.commits, "a revert of the last change takes its inventory with it");
});

test("the status shows the landing and its changes, and finds each by its commit", async t => {
  const f = service(t), run = f.config.runSteps;
  const a = f.submit("101-a", { "src/a.txt": "a\n" }), b = f.submit("102-b", { "src/b.txt": "b\n" }), big = f.submit("103-big", { "src/x.txt": "x\n" }, { alone: "its submitter asked" });
  let model: ReturnType<Service["status"]> | undefined, found: unknown;
  f.config.runSteps = async options => { if (!model) { model = f.status(); found = [a, b, big].map(entry => f.queue.answerFor(entry.sha)); } return run(options); };
  await drain(f.config);
  assert.equal(model!.version, 2);
  assert.equal(model!.checking!.sha, a.sha, "the first change is the one being checked, as ever");
  assert.deepEqual(model!.checking!.batch.map(({ id, issue }) => ({ id, issue })), [{ id: a.id, issue: 101 }, { id: b.id, issue: 102 }]);
  assert.equal(model!.checking!.tip, model!.checking!.batch[1]!.tip);
  // A reader from before shared landings looks for its commit in `checking`, then in `waiting`: none is ever missing.
  assert.deepEqual(model!.waiting.map(({ sha, landing }) => ({ sha, landing })), [{ sha: b.sha, landing: a.id }, { sha: big.sha, landing: undefined }]);
  assert.deepEqual(found, ["waiting", "waiting", "waiting"]);
  const text = statusText(model!);
  assert.match(text, /^ {2}2 changes land together, in this order:\n {2}1\. \S+ 101-a as [0-9a-f]{12}\n {2}2\. \S+ 102-b as [0-9a-f]{12}\nwaiting \(1\):\n {2}1\. \S+ 103-big by agent, alone: its submitter asked$/m);
});

test("a commit submitted twice is landed once", async t => {
  const f = service(t);
  const a = f.submit("101-a", { "src/a.txt": "a\n" }), again = f.queue.submit(a.sha, { branch: "101-a" });
  await drain(f.config);
  assert.equal(f.answer(a).state, "landed");
  assert.equal(f.answer(again).state, "landed");
  assert.match(f.answer(again).message, /already/);
  assert.equal(f.checks.length, 1);
});

test("a second key of a submission never joins its own landing", t => {
  const f = service(t);
  const a = f.submit("101-a", { "src/a.txt": "a\n" }), b = f.submit("102-b", { "src/b.txt": "b\n" });
  f.queue.take();
  // An interrupted retry left it behind.
  writeFileSync(join(f.home, "queue", `0-000000000000000-${a.id}.json`), JSON.stringify(a));
  assert.equal(f.queue.join()?.id, b.id);
  assert.deepEqual([f.queue.members().map(member => member.id), f.queue.waiting()], [[a.id, b.id], []]);
});

test("the first red prefix is found by bisection, and a rerun that cannot say ends it", async () => {
  for (let count = 2; count <= 6; count++) for (let at = 1; at <= count; at++) {
    const asked: number[] = [];
    assert.equal(await firstRedPrefix(count, async prefix => { asked.push(prefix); return prefix >= at ? "red" : "green"; }), at);
    assert.ok(asked.length <= Math.ceil(Math.log2(count)));
    assert.ok(!asked.includes(count), "the whole is known red");
  }
  assert.equal(await firstRedPrefix(4, async (): Promise<Rerun> => "unknown"), null);
});

test("the failed step runs again with what it needs, of what the landing ran", () => {
  const row = (name: string, verdict: StepResult["verdict"], accepted?: boolean): StepResult => ({ name, verdict, ...(accepted ? { accepted } : {}) } as StepResult);
  assert.equal(failedStep({ steps: [row("build", "PASS"), row("android", "SKIPPED", true), row("tests", "FAIL"), row("rustfmt", "FAIL")] }), "tests");
  assert.deepEqual(rerunSteps(["build", "rustfmt", "tests"], "tests"), ["build", "tests"]);
  assert.deepEqual(rerunSteps(["rustfmt", "tests"], "rustfmt"), ["rustfmt"]);
  assert.equal(rerunVerdict({ state: "green", steps: [row("tests", "PASS")] }, "tests"), "green");
  assert.equal(rerunVerdict({ state: "red", steps: [row("tests", "FAIL")] }, "tests"), "red");
  assert.equal(rerunVerdict({ state: "red", steps: [row("build", "FAIL")] }, "tests"), "unknown", "another step's red says nothing of this one");
  assert.equal(rerunVerdict({ state: "held", steps: [] }, "tests"), "unknown");
});

const RUNTIME = {
  "runtime/jvm/build.sh": fileInput(new URL("../../runtime/jvm/build.sh", import.meta.url)),
  "runtime/jvm/jdk.txt": fileInput(new URL("../../runtime/jvm/jdk.txt", import.meta.url)),
  "runtime/jvm/jar-date.txt": fileInput(new URL("../../runtime/jvm/jar-date.txt", import.meta.url)),
  "runtime/jvm/test-vm-flags.txt": fileInput(new URL("../../runtime/jvm/test-vm-flags.txt", import.meta.url)),
  "compiler/unicode/data/LICENSE": fileInput(new URL("../../compiler/unicode/data/LICENSE", import.meta.url)),
};
/** A repository whose JVM runtime is two small classes, built by the real recipe and JDK. */
function runtime(t: TestContext) {
  const f = service(t);
  /** The jar the sources in `at` build. */
  const build = (at: string): Buffer => {
    const jar = join(f.repo.dir, "built.jar"), env = { ...f.repo.env };
    chooseJdk(env, f.repo.env, at);
    const built = spawnTest("sh", [join(at, "runtime/jvm/build.sh"), jar], { env, encoding: "utf8" });
    assert.equal(built.status, 0, built.stderr);
    return readFileSync(jar);
  };
  const java = (name: string, body: string) => ({ [`runtime/jvm/src/${name}.java`]: `final class ${name} {\n  ${body}\n}\n` });
  /** Commit sources in `at` with the jar they build, as a runtime change is committed. */
  const commit = (at: string, sources: Record<string, string>, message: string) => {
    for (const [path, text] of Object.entries(sources)) { mkdirSync(dirname(join(at, path)), { recursive: true }); writeFileSync(join(at, path), text); }
    writeFileSync(join(at, RUNTIME_JAR), build(at));
    f.repo.git(["add", "-A"], at);
    f.repo.git(["commit", "-q", "-m", message], at);
    return f.repo.git(["rev-parse", "HEAD"], at);
  };
  for (const [path, from] of Object.entries(RUNTIME)) { mkdirSync(dirname(join(f.repo.root, path)), { recursive: true }); copyFileSync(from, join(f.repo.root, path)); }
  commit(f.repo.root, { ...java("Left", "static int left() { return 0; }"), ...java("Right", "static int right() { return 0; }") }, "the runtime");
  const change = (branch: string, ...commits: Record<string, string>[]) => {
    const at = join(f.repo.dir, "trees", branch);
    f.repo.git(["worktree", "add", "-q", "-b", branch, at, "main"]);
    for (const [n, sources] of commits.entries()) commit(at, sources, `${branch}, part ${n + 1}`);
    f.repo.git(["checkout", "-q", "--detach"], at);
    return f.queue.submit(f.repo.git(["rev-parse", "HEAD"], at), { branch });
  };
  /** Whether a landed commit's jar is the one its own sources build. */
  const matches = (sha: string) => {
    const at = join(f.repo.dir, "check", sha);
    f.repo.git(["worktree", "add", "-q", "--detach", at, sha]);
    return readFileSync(join(at, RUNTIME_JAR)).equals(build(at));
  };
  return { ...f, java, change, matches };
}

test("two changes to the JVM runtime land together, and at every commit the jar is its sources'", async t => {
  const f = runtime(t);
  const left = f.change("101-left", f.java("Left", "static int left() { return 1; }"));
  const right = f.change("102-right", f.java("Right", "static int right() { return 2; }"), f.java("Right", "static int right() { return 2 + Left.left(); }"));
  await drain(f.config);
  assert.deepEqual(f.states(left, right), ["landed", "landed"], f.logs.join("\n"));
  assert.deepEqual(f.answer(right).batch, [left.id, right.id]);
  const commits = [left, right].flatMap(entry => f.answer(entry).commits!);
  assert.equal(commits.length, 3);
  for (const commit of commits) assert.ok(f.matches(commit), commitMessage(f.git, commit));
  assert.match(commitMessage(f.git, commits[1]!), /^102-right, part 1\n+$/, "a rebuilt commit keeps its message");
  assert.equal(f.repo.git(["log", "-1", "--format=%an", commits[1]!]), "Agent", "and its author");
});

test("two source-only JVM changes land separately with reproducible jars", async t => {
  const f = runtime(t), base = f.main();
  const first = f.task("101-left", f.java("Left", "static int left() { return 1; }"), base);
  const second = f.task("102-right", f.java("Right", "static int right() { return 2; }"), base);
  for (const [sha, branch] of [[first, "101-left"], [second, "102-right"]] as const) {
    assert.ok(!changedPaths(f.git, base, sha).includes(RUNTIME_JAR));
    const previous = f.main(), entry = f.queue.submit(sha, {branch});
    await drain(f.config);
    const result = f.answer(entry);
    assert.equal(result.state, "landed", result.message);
    assert.equal(result.base, previous);
    assert.ok(f.matches(f.main()));
    assert.ok(changedPaths(f.git, previous, f.main()).includes(RUNTIME_JAR));
  }
});

test("incompatible merged JVM sources and competing edits to one Java method refuse landing", async t => {
  const f = runtime(t);
  const renamed = f.change("101-renamed", f.java("Left", "static int moved() { return 1; }"));
  const caller = f.change("102-caller", f.java("Right", "static int right() { return Left.left(); }"));
  const other = f.change("103-other", f.java("Left", "static int left() { return 3; }"));
  await drain(f.config);
  assert.deepEqual(f.states(renamed, caller, other), ["landed", "refused", "refused"]);
  assert.match(f.answer(caller).message, /could not rebuild runtime\/jvm\/nts-runtime\.jar from the replayed sources: [^]*Right\.java[^]*cannot find symbol/);
  assert.match(f.answer(other).message, /conflicts with main [0-9a-f]{12} in runtime\/jvm\/src\/Left\.java/);
});

test("two branches add JVM verify projects and land in separate checks", async t => {
  const f = service(t);
  const attributes = fileInput(new URL("../../.gitattributes", import.meta.url));
  const verifyList = "tooling/conformance/jvm-verify-programs.list";
  const reader = "tooling/conformance/jvm-verifies.ts";
  const fixture = (name: string) => ({
    [`tests/programs/${name}/tsconfig.json`]: '{"files":["main.ts"]}\n',
    [`tests/programs/${name}/main.ts`]: 'export const value = 1;\n',
  });
  const rows = (...names: string[]) => names.map(name => `../../tests/programs/${name}/tsconfig.json\n`).join("");
  const base = f.repo.commit({
    ".gitattributes": readFileSync(attributes, "utf8"), ...fixture("base"), [verifyList]: rows("base"),
    [reader]: "export const projects = [];\n",
  }, "list policy");
  const first = f.task("101-first", {...fixture("one"), [verifyList]: rows("base", "one"), [reader]: "export const projects = [1];\n"}, base);
  const second = f.task("102-second", {...fixture("two"), [verifyList]: rows("base", "two")}, base);
  const disagreement = f.task("103-conflict", {[reader]: "export const projects = [2];\n"}, base);
  for (const [sha, branch] of [[first, "101-first"], [second, "102-second"]] as const) {
    const entry = f.queue.submit(sha, {branch});
    await drain(f.config);
    assert.equal(f.answer(entry).state, "landed", f.answer(entry).message);
  }
  assert.equal(f.checks.length, 2);
  assert.equal(readFileSync(join(f.tree, verifyList), "utf8"), rows("base", "one", "two"));
  const entry = f.queue.submit(disagreement, {branch: "103-conflict"});
  await drain(f.config);
  assert.equal(f.answer(entry).state, "refused");
  assert.ok(f.answer(entry).message.includes(` in ${reader} `), f.answer(entry).message);
  assert.equal(f.checks.length, 2);
});

/** A change built on another's commit, as a stack's members are, and submitted to land after it. */
const behind = (f: Service, branch: string, edits: Readonly<Record<string, string | null>>, before: Entry, after = true): Entry =>
  f.queue.submit(f.task(branch, edits, before.sha), { branch, ...(after ? { after: before.sha } : {}) });

test("a change lands behind the one it names in one check, with only its own commits", async t => {
  const f = service(t), inventory = INVENTORY_PATHS["tooling-types"];
  // The landing drops a change's inventory edits, so what lands is not the commits the next one is built on.
  const pair = (n: number, after: boolean) => {
    const branch = `${n}-first`, path = `src/${n}.txt`;
    f.task(branch, { [path]: "one\n", [inventory]: `${n}\n` });
    const first = f.queue.submit(f.repo.commit({ [path]: "two\n", [inventory]: "0\n" }, "its second commit", join(f.repo.dir, "trees", branch)), { branch });
    return [first, behind(f, `${n + 1}-second`, { [path]: "three\n" }, first, after)] as const;
  };
  const [a, b] = pair(101, true);
  await drain(f.config);
  assert.deepEqual(f.states(a, b), ["landed", "landed"], f.logs.join("\n"));
  assert.equal(f.checks.length, 1, "checked together");
  assert.equal(f.answer(b).base, f.answer(a).tip);
  assert.equal(f.answer(b).commits?.length, 1);
  const [c, control] = pair(201, false);
  await drain(f.config);
  assert.deepEqual(f.states(c, control), ["landed", "refused"], "unnamed, it brings the other's commits again, and they conflict");
});

test("a refused change ends the ones behind it, and lands nothing of them", async t => {
  const f = service(t);
  const a = f.submit("101-a", { "RED-tests": "", "src/a.txt": "one\n" }), b = behind(f, "102-b", { "src/a.txt": "two\n" }, a), c = behind(f, "103-c", { "src/a.txt": "three\n" }, b);
  const free = f.submit("104-free", { "src/free.txt": "free\n" });
  const drained = await drain(f.config);
  assert.deepEqual(f.states(a, b, c, free), ["refused", "withdrawn", "withdrawn", "landed"], f.logs.join("\n"));
  assert.match(f.answer(b).message, new RegExp(`^withdrawn: it lands after ${a.id}, which was refused: red: `));
  assert.deepEqual(new Set(drained.answered.map(one => one.id)), new Set([a, b, c, free].map(one => one.id)), "each is among the drain's answers");
  assert.equal(existsSync(join(f.repo.root, "src/a.txt")), false);
});

test("a red change is found and refused on the change it lands after, which lands", async t => {
  const f = service(t);
  const a = f.submit("101-a", { "src/a.txt": "one\n" }), b = behind(f, "102-b", { "RED-tests": "", "src/a.txt": "two\n" }, a);
  await drain(f.config);
  assert.deepEqual(f.states(a, b), ["landed", "refused"], f.logs.join("\n"));
  assert.match(f.answer(b).message, /by itself on main [0-9a-f]{12}, after 2 changes together were red/);
  assert.equal(f.answer(a).batch, undefined, "it was checked again without the red one");
});

test("a change that conflicts beside the one it lands after waits, and is judged on the main that has it", async t => {
  const f = service(t);
  const other = f.submit("100-other", { "src/shared.txt": "other\n" });
  const a = f.submit("101-a", { "src/a.txt": "one\n" }), b = behind(f, "102-b", { "src/a.txt": "two\n", "src/shared.txt": "b\n" }, a);
  await drain(f.config);
  assert.deepEqual(f.states(other, a, b), ["landed", "landed", "refused"], f.logs.join("\n"));
  assert.match(f.answer(b).message, new RegExp(`conflicts with main ${f.answer(a).tip!.slice(0, 12)} in src/shared.txt `));
});
