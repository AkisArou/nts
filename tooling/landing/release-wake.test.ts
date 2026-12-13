import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { once } from "node:events";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";
import { lastReleaseWake, RELEASE_WAKE_EVERY_MS, RELEASE_WAKE_FILE, releaseWaker, wakeService } from "./release-wake.ts";

const CHECK = fileURLToPath(new URL("./check.ts", import.meta.url));
const TREE = dirname(dirname(dirname(CHECK)));

const home = (t: { after: (f: () => void) => void }) => {
  const dir = mkdtempSync(join(process.env.TMPDIR ?? tmpdir(), "landing-release-wake-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  return dir;
};

// 2026-12-13: a historical benchmark count's tooling raised the landing's
// runtime MemoryLow with no landing running; nothing released it until the
// next landing.
test("the line's check leaves a checking landing's protection alone and wakes for a stale one, reading the layers at most once a minute", t => {
  const dir = home(t), woken: string[] = [];
  let reads = 0, raised = true;
  const read = () => { reads++; return raised; };
  const check = releaseWaker(dir, RELEASE_WAKE_EVERY_MS, what => { woken.push(what); });
  writeFileSync(join(dir, "checking.json"), "{}");
  check("an agent's build", 0, read);
  assert.deepEqual([woken, reads], [[], 0], "a checking landing holds its own protection: nothing is read or woken");
  rmSync(join(dir, "checking.json"));

  check("an agent's build", RELEASE_WAKE_EVERY_MS, read);
  assert.deepEqual([woken, reads], [["an agent's build"], 1], "stale: woken");
  check("a gate run", 2 * RELEASE_WAKE_EVERY_MS - 1, read);
  assert.equal(reads, 1, "not read again from this process within the minute");
  check("a gate run", 2 * RELEASE_WAKE_EVERY_MS, read);
  assert.deepEqual(woken, ["an agent's build", "a gate run"], "again after it, while a layer stays raised");
  raised = false;
  check("a gate run", 3 * RELEASE_WAKE_EVERY_MS, read);
  assert.deepEqual([woken.length, reads], [2, 3], "every layer released: read, and nothing woken");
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

/** A HOME of the test's own, and a user manager of its own that records each service start. */
function ownManager(t: { after: (f: () => void) => void }) {
  const dir = home(t), bin = join(dir, "manager"), landing = join(dir, ".cache/nts-landing"), starts = join(bin, "starts");
  mkdirSync(bin, { recursive: true });
  mkdirSync(landing, { recursive: true });
  writeFileSync(starts, "");
  writeFileSync(join(bin, "systemctl"), "#!/bin/sh\nprintf 'inactive\\n'\n", { mode: 0o755 });
  writeFileSync(join(bin, "systemd-run"), `#!/bin/sh
[ "$1" != "--version" ] || exit 0
[ "$1" = "--user" ] && [ "$2" = "--unit=nts-landing-check" ] || exit 2
printf '%s\\n' "$2" >> "$(dirname "$0")/starts"
`, { mode: 0o755 });
  const env = { PATH: `${bin}:${process.env.PATH}`, HOME: dir, GIT_CONFIG_GLOBAL: "/dev/null", GIT_CONFIG_NOSYSTEM: "1" };
  return { env, landing, starts: () => readFileSync(starts, "utf8").split("\n").filter(Boolean) };
}

test("a job named like a check mode still reaches the queue's wake through check.ts", async t => {
  for (const what of ["--dry-run", "--owed-tests"]) {
    const manager = ownManager(t);
    const child = wakeService(what, TREE, manager.env);
    child.ref();
    const [code] = await once(child, "exit");
    assert.equal(code, 0, `check.ts wake-release --what ${what}`);
    const wake = lastReleaseWake(manager.landing);
    assert.equal(wake?.by.what, what, "the label is the job's name, never a mode");
    assert.equal(wake?.outcome, "ready: started nts-landing-check");
    assert.deepEqual(manager.starts(), ["--unit=nts-landing-check"]);
  }
});

test("control: a real --dry-run still dispatches to the worker proof, and wakes nothing", t => {
  const manager = ownManager(t);
  const proof = spawnSync(process.execPath, [CHECK, "--dry-run"], { cwd: TREE, env: manager.env, encoding: "utf8" });
  assert.equal(proof.status, 2, proof.stdout + proof.stderr);
  assert.match(proof.stdout, /^landing: usage: check\.ts <commit> --dry-run$/m);
  assert.equal(existsSync(join(manager.landing, RELEASE_WAKE_FILE)), false);
  assert.deepEqual(manager.starts(), []);
});
