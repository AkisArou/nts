// A process that mostly waits (admit.ts) runs lean: started without Node's
// compile cache it replaces itself, keeping its pid, with the lean flags and
// the cache, never holds the type stripper, and runs under its heap limit.
//
//   node --test tooling/gate/lean-process.test.ts
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { ADMIT_HEAP_FLAGS } from "./admit.ts";
import { LEAN_FLAGS, leanExec } from "./lean-process.ts";
import { testEnvironment } from "./test-environment.ts";
import { testScratch } from "./test-scratch.ts";

test("leanExec adds what is missing, keeps a launcher's cache, and leaves a lean process be", () => {
  const flags = [...LEAN_FLAGS, ...ADMIT_HEAP_FLAGS], root = () => "/cache";
  assert.deepEqual(leanExec(["--expose-gc"], { A: "1" }, flags, root), { flags: [...flags, "--expose-gc"], env: { A: "1", NODE_COMPILE_CACHE: "/cache" } });
  assert.deepEqual(leanExec(flags, {}, flags, root)?.env, { NODE_COMPILE_CACHE: "/cache" }, "lean flags without the cache: only the cache is added");
  assert.deepEqual(leanExec([], { NODE_COMPILE_CACHE: "/mine" }, flags, root)?.env, { NODE_COMPILE_CACHE: "/mine" }, "a launcher's own cache is kept");
  assert.equal(leanExec(flags, { NODE_COMPILE_CACHE: "/mine" }, flags, root), null);
});

// The fixture loads admit.ts's whole closure, as a waiting admit.ts does, then
// runs lean and reports what it holds.
const FIXTURE = `import { getHeapStatistics } from "node:v8";
import { ADMIT_HEAP_FLAGS } from ${JSON.stringify(new URL("./admit.ts", import.meta.url).href)};
import { leanProcess } from ${JSON.stringify(new URL("./lean-process.ts", import.meta.url).href)};
leanProcess(import.meta.url, ADMIT_HEAP_FLAGS);
process.stdout.write(JSON.stringify({ pid: process.pid, execArgv: process.execArgv, cache: process.env.NODE_COMPILE_CACHE ?? null, restarted: process.env.NTS_LEAN_RESTARTED ?? null,
  stripper: process.moduleLoadList.some(name => name.includes("amaro")), heapLimit: getHeapStatistics().heap_size_limit }));
`;

/** The most heap a lean admit.ts may hold: its 64 MiB old generation and a few MiB of young and code space. A waiter measured 15.7 MiB private, 42.5 before. */
const HEAP_BOUND = 80 * 2 ** 20;

test("a waiting admit.ts's closure runs lean: same pid, lean flags, the cache, no type stripper, and its heap bounded, cold cache or warm", t => {
  const dir = testScratch(t, "lean-process"), entry = join(dir, "waiter.ts"), cache = join(dir, "cache");
  writeFileSync(entry, FIXTURE);
  // A fixture runs with the cache off (test-environment.ts); this one tests the cache, so it owns one.
  const { NODE_DISABLE_COMPILE_CACHE: _off, ...env } = testEnvironment();
  for (const run of ["cold cache", "warm cache"]) {
    // The cold run strips every file once, keeps them and starts again from the cache.
    const child = spawnSync(process.execPath, [entry], { env: { ...env, NODE_COMPILE_CACHE: cache }, encoding: "utf8" });
    assert.equal(child.status, 0, child.stderr);
    const seen = JSON.parse(child.stdout) as { pid: number; execArgv: string[]; cache: string | null; restarted: string | null; stripper: boolean; heapLimit: number };
    assert.equal(seen.pid, child.pid, `${run}: the process replaced itself, keeping its pid`);
    for (const flag of [...LEAN_FLAGS, ...ADMIT_HEAP_FLAGS]) assert.ok(seen.execArgv.includes(flag), `${run}: ${flag}`);
    assert.equal(seen.cache, cache, `${run}: the launcher's compile cache`);
    assert.equal(seen.restarted, null, `${run}: the restart marker never reaches the command`);
    assert.equal(seen.stripper, false, `${run}: nothing was stripped in the process that runs`);
    assert.ok(seen.heapLimit <= HEAP_BOUND, `${run}: heap limit ${seen.heapLimit}, above ${HEAP_BOUND}`);
  }
});

test("with the compile cache off, as in a fixture, it still becomes lean, keeps its pid and runs its command", t => {
  const dir = testScratch(t, "lean-process-off"), entry = join(dir, "waiter.ts");
  writeFileSync(entry, FIXTURE);
  const env = testEnvironment();
  assert.equal(env.NODE_DISABLE_COMPILE_CACHE, "1");
  const child = spawnSync(process.execPath, [entry], { env, encoding: "utf8" });
  assert.equal(child.status, 0, child.stderr);
  const seen = JSON.parse(child.stdout) as { pid: number; execArgv: string[]; restarted: string | null; stripper: boolean };
  assert.equal(seen.pid, child.pid);
  for (const flag of [...LEAN_FLAGS, ...ADMIT_HEAP_FLAGS]) assert.ok(seen.execArgv.includes(flag), flag);
  assert.equal(seen.restarted, null, "one more start, never a loop");
  assert.equal(seen.stripper, true, "without the cache every start strips");
});
