import assert from "node:assert/strict";
import {mkdirSync, readFileSync, writeFileSync} from "node:fs";
import {join} from "node:path";
import {test} from "node:test";
import {fileURLToPath, pathToFileURL} from "node:url";
import {generatedJavaScript} from "../gate/generated-javascript.ts";
import {gitArguments} from "../gate/git-arguments/main.ts";
import {fileInput} from "../gate/reader-inputs/main.ts";
import {ownMemory} from "../gate/test-memory.ts";
import {spawnTest} from "../gate/test-wait.ts";
import {writeWorkerPresence} from "../landing/pool-presence.ts";
import {scratchRepo} from "../landing/scratch-repo.ts";
import {candidateDiskCapacity} from "./measure.ts";

// The script imports the historical copies. The current admission owners
// select this replay when their contract changes.
fileInput(new URL("../gate/admission.ts", import.meta.url));
fileInput(new URL("../gate/disk-capacity.ts", import.meta.url));

const GiB = 2 ** 30;

test("the 0cd07c4 probe admits oracle capture beside five attached workers with the run's disk capability", t => {
  const repo = scratchRepo(t, "historical-disk-admission");
  const historical = join(repo.dir, "historical"), archive = join(repo.dir, "historical.tar");
  mkdirSync(historical);
  // Both arms run the exact historical implementation. The archive has no
  // registered checkout, and the only pool it can see is this test's.
  const revision = "0cd07c4baf18aece08d8915a36fcfd62e4f8c126";
  const exported = spawnTest("git", gitArguments(["archive", "--output=" + archive, revision, "--",
    "tooling", "results/builds/cold-inner.json"]), {
    cwd: fileURLToPath(new URL("../..", import.meta.url)), env: repo.env, encoding: "utf8",
  });
  assert.equal(exported.status, 0, exported.stderr);
  const extracted = spawnTest("tar", ["-xf", archive, "-C", historical], { env: repo.env, encoding: "utf8" });
  assert.equal(extracted.status, 0, extracted.stderr);

  const pool = join(repo.dir, "pool");
  repo.commit({ "Cargo.toml": "[workspace]\n[profile.nts-dev]\ndebug=0\n" }, "fixture build policy");
  mkdirSync(pool);
  for (let slot = 1; slot <= 5; slot++) {
    const tree = join(pool, String(slot)), branch = `worker-${slot}`;
    repo.git(["worktree", "add", "-q", "-b", branch, tree, "main"]);
    writeWorkerPresence(tree, branch, "attached", 0);
  }
  const freeBytes = 62_130_425_856; // The incident's df -B1 reading.
  const owned = ownMemory(join(repo.dir, "machine"), { disk: { freeBytes, freeInodes: 2 ** 20 } });
  // The historical reader also requires the event-loop observation packets carried then.
  const packet = JSON.parse(readFileSync(owned.NTS_HOST_OBSERVATIONS, "utf8")) as object;
  writeFileSync(owned.NTS_HOST_OBSERVATIONS, JSON.stringify({ ...packet, loopDelay: { kind: "fixed", value: { count: 0, maxMs: null, p99Ms: null } } }));
  const control = join(repo.dir, "pool-capacity.json");
  writeFileSync(control, JSON.stringify({ version: 1, pool: { dir: pool, root: repo.root } }));
  const run = join(repo.dir, "run");
  mkdirSync(run);
  const script = generatedJavaScript(`
const [root, run, observations, disk] = process.argv.slice(1);
const { gateEnvironment } = await import(root + "/tooling/gate/canonical-environment.ts");
const { TemporaryAdmission } = await import(root + "/tooling/gate/admission.ts");
const planned = gateEnvironment(process.env, { run, standalone: true, owned: {
  ...JSON.parse(observations), NTS_DISK_CAPACITY: disk,
} });
const stop = new AbortController();
let receipt;
try {
  const measured = await new TemporaryAdmission({ path: run, context: { kind: "standalone" },
    reservedBytes: 2 ** 30, env: planned.env }).acquire({
    what: "oracle dependency capture", signal: stop.signal,
    report: (line, snapshot) => {
      receipt = { ...snapshot, line };
      stop.abort();
    },
  });
  measured.lease.release();
  receipt = measured.snapshot;
} catch (error) {
  if (!stop.signal.aborted || error.name !== "AbortError") throw error;
}
process.stdout.write(JSON.stringify({ ...receipt, canonical: planned.report.canonical }));
`);
  const replay = (packet: string) => {
    const child = spawnTest(process.execPath, ["--input-type=module", "-e", script,
      pathToFileURL(historical).href, run, JSON.stringify(owned), packet], {
      env: { PATH: repo.env.PATH, HOME: repo.env.HOME }, encoding: "utf8",
    });
    assert.equal(child.status, 0, child.stderr);
    return JSON.parse(child.stdout) as { freeBytes: number; diskFloorBytes: number; buildPromisesBytes: number;
      admitted: boolean; canonical: boolean; line?: string };
  };
  const before = replay(control), after = replay(candidateDiskCapacity(undefined, run));
  for (const arm of [before, after]) {
    assert.equal(arm.freeBytes, freeBytes);
    assert.equal(arm.diskFloorBytes, 40 * GiB);
    assert.equal(arm.canonical, true);
  }
  assert.equal(before.buildPromisesBytes, 35 * GiB);
  assert.equal(before.admitted, false);
  assert.match(before.line ?? "", /oracle dependency capture waits for 1\.0 GiB.+35\.0 GiB promised to builds/);
  assert.equal(after.buildPromisesBytes, 0);
  assert.equal(after.admitted, true);
});
