// admit.ts waits, before its job enters the machine's line, while a disk the
// job writes is below its floor; `--status` names that disk and what is free
// there. The free space is the test's own observation, never this machine's.
//
//   node --test tooling/gate/admit-disk.test.ts
import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { describeStatus, lineStatus } from "./admit.ts";
import { generatedJavaScript } from "./generated-javascript.ts";
import { fixtureEnvironment } from "./test-environment.ts";
import { ownMemory, withoutHanded } from "./test-memory.ts";
import { testScratch } from "./test-scratch.ts";
import { startTestUnit, testUserManager } from "./test-unit.ts";
import { waitFor } from "./test-wait.ts";
import { toolingSliceArgs } from "./tooling-slice.ts";

const ADMIT = fileURLToPath(new URL("./admit.ts", import.meta.url));
const GiB = 2 ** 30;

test("a job waits for its disk before the line, --status names the disk and its free space, and a job inside the started one does not wait", async t => {
  const root = testScratch(t, "admit-disk"), own = join(root, "memory"), ran = join(root, "ran");
  const free = (gib: number) => ownMemory(own, { disk: { freeBytes: gib * GiB, freeInodes: 100, mount: "/mnt/nts-data" } });
  const memory = free(39), env = withoutHanded(fixtureEnvironment(t, memory));
  // The job, once started, puts its disk below the floor again and starts a job inside itself.
  const script = join(root, "job.mjs");
  writeFileSync(script, generatedJavaScript(`import {spawnSync} from 'node:child_process';
import {appendFileSync,readFileSync} from 'node:fs';
import {durableRecord} from ${JSON.stringify(new URL("./durable-record.ts", import.meta.url).href)};
const file=process.env.NTS_HOST_OBSERVATIONS,packet=JSON.parse(readFileSync(file,'utf8'));
packet.disk.freeBytes=${39 * GiB};
durableRecord(file,packet);
appendFileSync(${JSON.stringify(ran)},'job\\n');
const inside=spawnSync(process.execPath,[${JSON.stringify(ADMIT)},'--key','disk-inside','--what','a job inside','--','/bin/sh','-c',${JSON.stringify(`echo inside >> '${ran}'`)}],{stdio:'inherit'});
process.exit(inside.status??1);
`));
  const unit = `nts-1846-admit-disk-${randomUUID().slice(0, 8)}`;
  const job = startTestUnit([...toolingSliceArgs(env, "agent"), `--unit=${unit}`, "--collect", "--wait", "--pipe", "--quiet", "-p", "CPUAffinity=0-3 6-31",
    ...Object.entries(env).filter((row): row is [string, string] => row[1] !== undefined).map(([name, value]) => `--setenv=${name}=${value}`),
    process.execPath, ADMIT, "--key", "disk-probe", "--what", "a disk probe", "--writes", root, "--", process.execPath, script], { env });
  t.after(async () => { testUserManager("systemctl", ["stop", `${unit}.service`], { env }); await job.ended; });

  await waitFor("the job's disk wait in the status", () => lineStatus(env, null).disk_waiting.length > 0, { stopped: () => job.stopped() });
  const status = lineStatus(env, null);
  assert.deepEqual(status.disk_waiting.map(wait => [wait.what, wait.disk, wait.free_bytes, wait.floor_bytes]), [["a disk probe", "/mnt/nts-data", 39 * GiB, 40 * GiB]]);
  assert.match(describeStatus(status), /waiting for disk \(1\):\n    \/mnt\/nts-data: 39\.0 GiB free, below its 40\.0 GiB floor  waited \d+ s  pid \d+  a disk probe\n/);
  assert.deepEqual([status.line, status.started, existsSync(ran)], [[], [], false], "it holds no place in the line and has not started");

  free(41);
  const ended = await job.ended;
  assert.equal(ended.status, 0, ended.stdout + ended.stderr);
  assert.equal(readFileSync(ran, "utf8"), "job\ninside\n", "it starts once its disk admits, and the job inside it starts below the floor");
  assert.deepEqual(lineStatus(env, null).disk_waiting, []);
});
