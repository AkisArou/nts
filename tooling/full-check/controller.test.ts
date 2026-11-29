import assert from "node:assert/strict";
import {existsSync} from "node:fs";
import {test} from "node:test";
import {fileURLToPath} from "node:url";
import {generatedJavaScript} from "../gate/generated-javascript.ts";
import {versionedRecord} from "../gate/state-file.ts";
import {fixtureEnvironment} from "../gate/test-environment.ts";
import {spawnTest, waitFor} from "../gate/test-wait.ts";
import {scratchRepo} from "../landing/scratch-repo.ts";
import {admitController, CONTROLLER_FAILURES, controllerChild, followMain, newerSupervisor, selectController, STABLE_MS, type ControllerSelection} from "./controller.ts";
import {Git} from "./git.ts";
import {layout} from "./layout.ts";
import {newMeasurement, RUN_LIFECYCLE_FLOOR_S} from "./measure.ts";
import {fullCheckStatus, statusText} from "./service.ts";
import {emptyState, readState, writeState} from "./state.ts";

const GOOD = "a".repeat(40), BAD = "b".repeat(40), NEXT = "c".repeat(40);
type Effects = Parameters<typeof followMain>[0];

function fixture() {
  let refs = {main: BAD, verified: GOOD}, stopping = false, now = 0;
  const receipts: ControllerSelection[] = [], prepared: string[] = [];
  const fx: Effects = {
    refs: () => refs,
    update: () => assert.fail("unexpected supervisor update"),
    updateTarget: () => null,
    lockTree: () => () => {},
    needsCheckout: commit => commit !== prepared.at(-1),
    prepare: commit => { prepared.push(commit); },
    start: () => assert.fail("unscripted start"),
    save: state => { receipts.push(state); },
    now: () => now,
    wallNow: () => now,
    wait: async () => {},
    log: () => {},
    stopping: () => stopping,
  };
  return {fx, receipts, prepared, move: (main: string, verified = GOOD) => { refs = {main, verified}; },
    time: (elapsed: number) => { now += elapsed; }, stop: () => { stopping = true; }};
}

for (const crash of [false, true]) test(`main ${crash ? "crash loops" : "fails to start"} three times, falls back and follows the next main`, async () => {
  const {fx, receipts, prepared, move, stop} = fixture();
  let attempts = 0, fallbackPolls = 0, joined = true;
  fx.start = () => {
    assert.equal(joined, true, "the previous child has closed");
    const commit = prepared.at(-1), ready = crash || commit !== BAD ? 0 : null;
    if (commit === BAD && ++attempts === 1 && !crash) throw Error("spawn refused");
    let close!: (value: string) => void;
    joined = false;
    const closed = new Promise<string>(resolve => { close = why => { joined = true; resolve(why); }; });
    return {closed, ready: () => ready, stop: () => assert.fail("handoff signalled the child"), handoff: async () => { close("exit 0"); return true; }, poll: async () => {
      if (commit === BAD) { close("exit 1"); return closed; }
      if (commit === GOOD && ++fallbackPolls === 2) move(NEXT, BAD);
      if (commit === NEXT) { close("fixture ended"); stop(); }
      return null;
    }};
  };
  await followMain(fx, null);
  assert.deepEqual(prepared, [BAD, BAD, BAD, GOOD, NEXT]);
  const fallback = receipts.find(row => row.commit === GOOD && row.ready)!;
  assert.equal(fallback.main, BAD);
  assert.equal(fallback.failures, CONTROLLER_FAILURES);
  assert.match(fallback.reason!, crash ? /crashed: exit 1/ : /failed to start: exit 1/);
  const status = fullCheckStatus(emptyState(), {
    main: BAD, verified: GOOD, unverified: [], landedAt: () => assert.fail("no landing time"),
    controller: {pid: 1, alive: true}, count: null, selection: fallback, now: new Date(0),
  });
  const line = statusText(status).split("\n")[0]!;
  assert.ok(line.includes(`verified fallback ${GOOD} after 3 failures at main ${BAD}`), line);
  assert.equal(status.controller.selection?.commit, GOOD);
  assert.equal(receipts.at(-1)?.failures, 0);
  assert.equal(receipts.at(-1)?.commit, NEXT);
  assert.equal(receipts.at(-1)?.rescue, GOOD, "verified can have advanced onto the rejected main");
});

test("a stable controller clears earlier crashes before the next unexpected exit", async () => {
  const {fx, receipts, prepared, time, stop} = fixture();
  let attempts = 0;
  fx.start = () => {
    const attempt = ++attempts, ready = fx.now();
    return {closed: Promise.resolve("exit 1"), ready: () => ready, stop: () => {},
      poll: async () => {
        if (attempt === 3) time(STABLE_MS);
        if (attempt === 4) stop();
        return "exit 1";
      }};
  };
  await followMain(fx, null);
  assert.deepEqual(prepared, [BAD, BAD, BAD, BAD]);
  assert.ok(receipts.some(row => row.failures === 2));
  assert.ok(receipts.some(row => row.stable && row.failures === 0));
  assert.equal(receipts.at(-1)?.failures, 1);
});

test("verified replaces the supervisor after the controller closes, with its measurement still in flight", async t => {
  const repo = scratchRepo(t, "supervisor-update"), boot = repo.git(["rev-parse", "HEAD"]);
  const legacy = repo.commit({"README.md": "legacy"}, "verified before the supervisor");
  const newer = repo.commit({"tooling/full-check/controller.ts": "// supervisor entry"}, "new supervisor");
  const installed = layout(repo.dir), git = new Git(installed.controller, repo.env);
  repo.git(["worktree", "add", "--detach", installed.controller, boot]);
  assert.equal(newerSupervisor(git, legacy, []), null);
  assert.equal(newerSupervisor(git, newer, [newer]), null);

  const {fx, move} = fixture();
  let childAlive = false, updated: string | null = null;
  const state = emptyState();
  const measurement = {...newMeasurement("owned-fixture-gate", installed.runs, new Date(0), {
    commit: BAD, controller: boot, label: "core", steps: ["tests"], options: {rank: "full-check"},
  }), owner: "core" as const};
  state.measurement = measurement;
  writeState(installed.state, state);
  fx.updateTarget = (state, refs) => newerSupervisor(git, refs.verified, state.rejected);
  fx.start = () => {
    childAlive = true;
    let close!: (why: string) => void;
    const closed = new Promise<string>(resolve => { close = resolve; });
    return {closed, ready: () => 0, stop: () => assert.fail("handoff signalled the child"),
      handoff: async () => { childAlive = false; close("exit 0"); return true; },
      poll: async () => { move(BAD, newer); return null; }};
  };
  fx.update = commit => {
    assert.equal(childAlive, false);
    repo.git(["checkout", "--detach", commit], installed.controller);
    updated = commit;
    return true;
  };
  assert.equal(await followMain(fx, null), true);
  assert.equal(updated, newer);
  assert.equal(git.commit("HEAD"), newer);
  assert.deepEqual(readState(installed.state).measurement, measurement);
});

test("the installed supervisor refuses a second start until its first child closes", async t => {
  const env = fixtureEnvironment(t), child = controllerChild(() => 0), root = env.HOME!;
  const source = generatedJavaScript('process.send("ready"); process.on("message", (message) => { if (message.handoff) process.disconnect(); });');
  const start = () => child.start(process.execPath, "--eval", [source], root, env);
  const first = start();
  t.after(async () => { first.stop(); await first.closed; });
  await waitFor("the controller child to say it is ready", () => first.ready() !== null);
  assert.throws(start, /already alive/);
  assert.equal(await first.handoff!(NEXT), true);
  assert.equal(await first.closed, "exit 0");
  assert.equal(await first.handoff!(NEXT), false);
  const next = start();
  try { await waitFor("the next controller child to say it is ready", () => next.ready() !== null); }
  finally { next.stop(); await next.closed; }
});

test("count keeps the old child working, then a stuck handoff stays visible without a second child", async () => {
  const {fx, receipts, move, stop} = fixture();
  const request = Promise.withResolvers<void>(), close = Promise.withResolvers<string>();
  let starts = 0, cycles = 0, counting = false, locked = false;
  fx.lockTree = () => {
    if (counting) return null;
    assert.equal(locked, false);
    locked = true;
    return () => { locked = false; };
  };
  fx.prepare = commit => {
    assert.equal(locked, true);
    assert.equal(commit, starts === 0 ? BAD : NEXT);
  };
  fx.start = () => {
    if (++starts === 2) return {closed: Promise.resolve("exit 0"), ready: () => 0, stop: () => {},
      poll: async () => { stop(); return "exit 0"; }};
    return {closed: close.promise, ready: () => 0, stop: () => assert.fail("the stalled child was signalled"),
      async handoff() { assert.equal(counting, false); assert.equal(locked, true); request.resolve(); return true; },
      poll: async () => {
        if (++cycles === 1) { counting = true; move(NEXT); }
        if (cycles === 3) counting = false;
        return null;
      }};
  };
  const finished = followMain(fx, null);
  await request.promise;
  assert.equal(cycles, 3, "old child kept running while count owned the lock");
  const status = fullCheckStatus(emptyState(), {main: NEXT, verified: GOOD, unverified: [],
    landedAt: () => "", controller: {pid: 1, alive: true}, count: null, selection: receipts.at(-1)!,
    now: new Date(RUN_LIFECYCLE_FLOOR_S * 1000),
  });
  assert.match(statusText(status), /handoff to c{40} pending since .*; controller handoff exceeds the measurement lifecycle floor/);
  assert.equal(starts, 1);
  close.resolve("exit 0");
  await finished;
  assert.equal(starts, 2);
});

test("a crash restarts the same prepared code while count holds the shared lock", async () => {
  const {fx, stop} = fixture();
  let attempts = 0, lockAttempts = 0;
  fx.lockTree = () => { assert.equal(++lockAttempts, 1, "count now holds the shared lock"); return () => {}; };
  fx.start = () => ({closed: Promise.resolve("exit 1"), ready: () => 0, stop: () => {}, handoff: async () => false,
    poll: async () => { if (++attempts === 2) stop(); return "exit 1"; }});
  await followMain(fx, null);
  assert.equal(attempts, 2);
});

test("a supervisor update blocked by count still paces and counts failed starts on main", async () => {
  const {fx, receipts, prepared, stop} = fixture();
  let waits = 0, crashes = 0;
  const counting = () => waits < CONTROLLER_FAILURES;
  fx.updateTarget = () => counting() ? NEXT : null;
  fx.lockTree = () => counting() ? null : () => {};
  fx.needsCheckout = commit => commit !== BAD;
  fx.wait = async () => { waits++; };
  fx.start = () => {
    const onMain = prepared.at(-1) === BAD;
    return {closed: Promise.resolve("exit 1"), ready: () => null,
      stop: () => assert.fail("the child exited by itself"), handoff: () => assert.fail("count owns the lock"),
      poll: async () => {
        if (onMain) {
          assert.ok(counting());
          assert.equal(waits, crashes++);
        } else stop();
        return "exit 1";
      }};
  };
  await followMain(fx, null);
  assert.equal(crashes, CONTROLLER_FAILURES);
  assert.equal(waits, crashes);
  assert.deepEqual(prepared, [BAD, BAD, BAD, GOOD]);
  assert.deepEqual(receipts.at(-1)?.rejected, [BAD]);
  assert.equal(receipts.at(-1)?.commit, GOOD);
  assert.equal(receipts.at(-1)?.reason, "failed to start: exit 1");
});

test("only the supervisor's selected worktree gets controller write authority", t => {
  const repo = scratchRepo(t, "controller-authority"), paths = layout(repo.dir);
  const verified = repo.git(["rev-parse", "HEAD"]), main = repo.commit({"README.md": "landed"}, "main");
  repo.git(["worktree", "add", "--detach", paths.controllerRun, main]);
  const selected = selectController({main, verified}, null);
  versionedRecord(paths.controllerReceipt, 1, selected);
  const worker = new Git(paths.controllerRun, repo.env);
  assert.equal(admitController(paths, paths.controllerRun, worker, true).commit, main);
  assert.throws(() => admitController(paths, repo.root, new Git(repo.root, repo.env), true), /installed supervisor/);
  assert.throws(() => admitController(paths, paths.controllerRun, worker, false), /installed supervisor/);
  repo.commit({"README.md": "new main"}, "next landing");
  assert.throws(() => admitController(paths, paths.controllerRun, worker, true), /selected accepted revision/);

  const entry = fileURLToPath(new URL("./service.ts", import.meta.url));
  const result = spawnTest(process.execPath, [entry, "--once"], {env: repo.env, encoding: "utf8"});
  assert.equal(result.status, 1, result.stdout + result.stderr);
  assert.match(result.stdout + result.stderr, /installed supervisor/);
  assert.equal(existsSync(layout(repo.env.HOME + "/.cache").state), false);
});
