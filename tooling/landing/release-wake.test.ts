import assert from "node:assert/strict";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { lastReleaseWake, RELEASE_WAKE_EVERY_MS, RELEASE_WAKE_FILE, releaseWaker } from "./release-wake.ts";

const home = (t: { after: (f: () => void) => void }) => {
  const dir = mkdtempSync(join(process.env.TMPDIR ?? tmpdir(), "landing-release-wake-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  return dir;
};

// 2026-12-13: a historical benchmark count's tooling raised the landing's
// runtime MemoryLow with no landing running; nothing released it until the
// next landing.
test("the line's waker leaves a checking landing's protection alone and wakes for a stale one at most once a minute", t => {
  const dir = home(t), woken: string[] = [];
  const seen = releaseWaker(dir, RELEASE_WAKE_EVERY_MS, what => { woken.push(what); });
  writeFileSync(join(dir, "checking.json"), "{}");
  seen("an agent's build", 0);
  assert.deepEqual(woken, [], "a checking landing holds its own protection: nothing is woken");
  rmSync(join(dir, "checking.json"));

  seen("an agent's build", 1_000);
  assert.deepEqual(woken, ["an agent's build"], "stale: woken");
  seen("a gate run", 1_000 + RELEASE_WAKE_EVERY_MS - 1);
  assert.equal(woken.length, 1, "not again from this process within the minute");
  seen("a gate run", 1_000 + RELEASE_WAKE_EVERY_MS);
  assert.deepEqual(woken, ["an agent's build", "a gate run"], "again after it, while the protection stays raised");
});

test("the last wake reads back as recorded, and its absence as none", t => {
  const dir = home(t);
  assert.equal(lastReleaseWake(dir), null);
  const wake = { version: 1, at: "2026-12-13T01:20:02.000Z", by: { pid: 4577, what: "an agent's build" }, outcome: "ready: started nts-landing-check" };
  writeFileSync(join(dir, RELEASE_WAKE_FILE), JSON.stringify(wake));
  assert.deepEqual(lastReleaseWake(dir), wake);
  writeFileSync(join(dir, RELEASE_WAKE_FILE), JSON.stringify({ ...wake, version: 2 }));
  assert.throws(() => lastReleaseWake(dir), /version/);
});
