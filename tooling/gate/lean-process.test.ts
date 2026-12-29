// A process that mostly waits (admit.ts, a gate run's run.mjs) runs lean:
// started without Node's compile cache it replaces itself, keeping its pid,
// with its flags and the cache, and never holds the type stripper. admit.ts
// runs under its heap limit; a gate run keeps V8's own sizes, since it builds
// its summary in memory.
//
//   node --test tooling/gate/lean-process.test.ts
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { closeSync, openSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { ADMIT_HEAP_FLAGS } from "./admit.ts";
import { handedOver, LEAN_FLAGS, leanExec } from "./lean-process.ts";
import { testEnvironment } from "./test-environment.ts";
import { testScratch } from "./test-scratch.ts";

test("leanExec adds what is missing, keeps a launcher's cache, and leaves a lean process be", () => {
  const flags = [...LEAN_FLAGS, ...ADMIT_HEAP_FLAGS], root = () => "/cache";
  assert.deepEqual(leanExec(["--expose-gc"], { A: "1" }, flags, root), { flags: [...flags, "--expose-gc"], env: { A: "1", NODE_COMPILE_CACHE: "/cache" } });
  assert.deepEqual(leanExec(flags, {}, flags, root)?.env, { NODE_COMPILE_CACHE: "/cache" }, "lean flags without the cache: only the cache is added");
  assert.deepEqual(leanExec([], { NODE_COMPILE_CACHE: "/mine" }, flags, root)?.env, { NODE_COMPILE_CACHE: "/mine" }, "a launcher's own cache is kept");
  assert.equal(leanExec(flags, { NODE_COMPILE_CACHE: "/mine" }, flags, root), null);
  // With the cache off (a fixture) there is no cache to gain: only missing flags start it again.
  assert.equal(leanExec([], { NODE_DISABLE_COMPILE_CACHE: "1" }, [], root), null, "a gate run in a fixture starts once");
  assert.deepEqual(leanExec([], { NODE_DISABLE_COMPILE_CACHE: "1" }, flags, root), { flags, env: { NODE_DISABLE_COMPILE_CACHE: "1" } });
});

// Each fixture runs lean as its command does and reports what it holds. The
// admit.ts one loads admit.ts's whole closure, as a waiting admit.ts does.
const REPORT = `process.stdout.write(JSON.stringify({ pid: process.pid, execArgv: process.execArgv, cache: process.env.NODE_COMPILE_CACHE ?? null, restarted: process.env.NTS_LEAN_RESTARTED ?? null,
  stripper: process.moduleLoadList.some(name => name.includes("amaro")), heapLimit: getHeapStatistics().heap_size_limit }));
`;
const LEAN = JSON.stringify(new URL("./lean-process.ts", import.meta.url).href);
const ADMIT_FIXTURE = `import { getHeapStatistics } from "node:v8";
import { ADMIT_HEAP_FLAGS } from ${JSON.stringify(new URL("./admit.ts", import.meta.url).href)};
import { LEAN_FLAGS, leanProcess } from ${LEAN};
leanProcess(import.meta.url, [...LEAN_FLAGS, ...ADMIT_HEAP_FLAGS]);
${REPORT}`;
const RUN_FIXTURE = `import { getHeapStatistics } from "node:v8";
import { leanProcess } from ${LEAN};
leanProcess(import.meta.url);
${REPORT}`;
type Seen = { pid: number; execArgv: string[]; cache: string | null; restarted: string | null; stripper: boolean; heapLimit: number };

/** Runs `fixture` twice against a fresh compile cache, cold then warm, and returns what each start held. */
function runFixture(t: Parameters<typeof testScratch>[0], name: string, fixture: string): { run: string; seen: Seen; cache: string }[] {
  const dir = testScratch(t, name), entry = join(dir, "command.ts"), cache = join(dir, "cache");
  writeFileSync(entry, fixture);
  // A fixture runs with the cache off (test-environment.ts); this one tests the cache, so it owns one.
  const { NODE_DISABLE_COMPILE_CACHE: _off, ...env } = testEnvironment();
  return ["cold cache", "warm cache"].map(run => {
    // The cold run strips every file once, keeps them and starts again from the cache.
    const child = spawnSync(process.execPath, [entry], { env: { ...env, NODE_COMPILE_CACHE: cache }, encoding: "utf8" });
    assert.equal(child.status, 0, child.stderr);
    const seen = JSON.parse(child.stdout) as Seen;
    assert.equal(seen.pid, child.pid, `${run}: the process replaced itself, keeping its pid`);
    assert.equal(seen.cache, cache, `${run}: the launcher's compile cache`);
    assert.equal(seen.restarted, null, `${run}: the restart marker never reaches the command`);
    assert.equal(seen.stripper, false, `${run}: nothing was stripped in the process that runs`);
    return { run, seen, cache };
  });
}

/** The most heap a lean admit.ts may hold: its 64 MiB old generation and a few MiB of young and code space. A waiter measured 15.7 MiB private, 42.5 before. */
const HEAP_BOUND = 80 * 2 ** 20;

test("a waiting admit.ts's closure runs lean: same pid, lean flags, the cache, no type stripper, and its heap bounded, cold cache or warm", t => {
  for (const { run, seen } of runFixture(t, "lean-admit", ADMIT_FIXTURE)) {
    for (const flag of [...LEAN_FLAGS, ...ADMIT_HEAP_FLAGS]) assert.ok(seen.execArgv.includes(flag), `${run}: ${flag}`);
    assert.ok(seen.heapLimit <= HEAP_BOUND, `${run}: heap limit ${seen.heapLimit}, above ${HEAP_BOUND}`);
  }
});

test("a gate run starts lean from the cache alone: no type stripper, and V8's own sizes for the summary it builds", t => {
  for (const { run, seen } of runFixture(t, "lean-run", RUN_FIXTURE)) {
    // Control for the admit.ts case: the same start without its flags keeps V8's sizes and heap limit.
    for (const flag of [...LEAN_FLAGS, ...ADMIT_HEAP_FLAGS]) assert.ok(!seen.execArgv.includes(flag), `${run}: ${flag}`);
    assert.ok(seen.heapLimit > HEAP_BOUND, `${run}: heap limit ${seen.heapLimit}, at most ${HEAP_BOUND}`);
  }
});

test("with the compile cache off, as in a fixture, it still becomes lean, keeps its pid and runs its command, starting no more than once", t => {
  for (const [name, fixture, flags] of [["lean-admit-off", ADMIT_FIXTURE, [...LEAN_FLAGS, ...ADMIT_HEAP_FLAGS]], ["lean-run-off", RUN_FIXTURE, []]] as const) {
    const dir = testScratch(t, name), entry = join(dir, "command.ts");
    writeFileSync(entry, fixture);
    const env = testEnvironment();
    assert.equal(env.NODE_DISABLE_COMPILE_CACHE, "1");
    const child = spawnSync(process.execPath, [entry], { env, encoding: "utf8" });
    assert.equal(child.status, 0, child.stderr);
    const seen = JSON.parse(child.stdout) as Seen;
    assert.equal(seen.pid, child.pid, name);
    for (const flag of flags) assert.ok(seen.execArgv.includes(flag), `${name}: ${flag}`);
    assert.equal(seen.restarted, null, `${name}: one more start, never a loop`);
    assert.equal(seen.stripper, true, `${name}: without the cache every start strips`);
  }
});

test("handedOver names what a replaced image would lose", () => {
  assert.equal(handedOver({}, false, false), null);
  assert.match(handedOver({ NTS_GATE_LOCK_FD: "8" }, false, false)!, /gate lock on descriptor 8/);
  assert.equal(handedOver({}, true, false), "an IPC channel");
  assert.equal(handedOver({}, false, true), "a host-state grant");
});

// A gate run handed the tree's gate lock on descriptor 8 (pinned.sh, a landing,
// the full check) checks it with GateResource.inherited after its lean start.
const GATE = JSON.stringify(new URL("./gate-resource.ts", import.meta.url).href);
const HANDED_FIXTURE = (start: string) => `import { GateResource } from ${GATE};
import { LEAN_FLAGS, leanProcess } from ${LEAN};
${start}
let held;
try { held = GateResource.inherited(process.argv[2]) !== null; } catch (error) { held = String(error instanceof Error ? error.message : error); }
process.stdout.write(JSON.stringify({ pid: process.pid, held }));
`;

test("a process handed the gate lock never replaces itself: the lock still names its file after a cold-cache lean start; replaced, it would not", t => {
  const dir = testScratch(t, "lean-handed"), lock = join(dir, "gate.lock"), cache = join(dir, "cache");
  writeFileSync(lock, "");
  const { NODE_DISABLE_COMPILE_CACHE: _off, ...env } = testEnvironment();
  const run = (name: string, start: string) => {
    const entry = join(dir, `${name}.ts`), fd = openSync(lock, "a");
    writeFileSync(entry, HANDED_FIXTURE(start));
    try {
      const child = spawnSync(process.execPath, [entry, lock], { env: { ...env, NODE_COMPILE_CACHE: join(cache, name), NTS_GATE_LOCK_FD: "8" },
        stdio: ["ignore", "pipe", "pipe", null, null, null, null, null, fd], encoding: "utf8" });
      assert.equal(child.status, 0, child.stderr);
      return JSON.parse(child.stdout) as { pid: number; held: boolean | string };
    } finally { closeSync(fd); }
  };
  // A gate run and an admit.ts, each with a cold cache: unhanded, each would start again.
  assert.equal(run("gate-run", "leanProcess(import.meta.url);").held, true, "a gate run keeps its lock");
  assert.equal(run("admit", "leanProcess(import.meta.url, [...LEAN_FLAGS, '--max-old-space-size=64']);").held, true, "an admit.ts keeps its lock");
  // Control: the same start replacing itself, as leanProcess would without the rule, loses the descriptor.
  const replaced = run("replaced", "if (process.argv[3] !== 'replaced') process.execve!(process.execPath, [process.argv[0]!, ...LEAN_FLAGS, ...process.argv.slice(1, 3), 'replaced']);");
  assert.match(String(replaced.held), /gate lock descriptor names another file|EBADF/, "a replaced image holds one of Node's own descriptors on 8");
});
