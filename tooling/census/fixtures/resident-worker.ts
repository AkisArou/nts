import { waitFor, testProcessResult, TEST_HANG_MS } from "../../gate/test-wait.ts";
// Fake compiler input for the real resident worker pool's kernel controls.
import { createInterface } from "node:readline";
import { closeSync, constants, existsSync, openSync, readdirSync, readFileSync, readSync, watch, writeFileSync } from "node:fs";
import { join } from "node:path";
import { compileSync, inResidentWorker } from "../worker-memory.ts";
import { durableRecord } from "../../gate/durable-record.ts";
if (!inResidentWorker()) throw new Error("fixture outside resident scope");
const directory = process.argv[2];
const deadlineWait = (path: string) => waitFor(`resident fixture barrier ${path}`,()=>existsSync(path));
// `exit-<index>` ends this worker between cases, with no OOM and no case in
// flight: a worker lost while its pool waits on its behalf.
if (process.argv[3] !== undefined) {
  const marker = `exit-${process.argv[3]}`;
  watch(directory, (_, name) => { if (name === marker) process.exit(19); }).unref();
  // The pool may wait on this worker's behalf before it has loaded: a marker
  // written before the watch began is found here.
  if (existsSync(join(directory, marker))) process.exit(19);
}
for await (const path of createInterface({ input: process.stdin })) {
  let held: Buffer | undefined;
  if (path.startsWith("hold")) {
    // Holds its case, and with it the case's token, until its scope is stopped.
    durableRecord(join(directory, `busy-${process.argv[3]}`), path);
    await new Promise(() => {});
  }
  if (path === "idle-holder") {
    const release = openSync(join(directory, "release-idle"), constants.O_RDWR);
    const released = Buffer.alloc(1);
    // At aggregate OOM, RSS share of 768 MiB × 1000 + oom_score_adj:
    // the holder scores at least 400/768 × 1000 + 1000 ≈ 1521, while
    // the trigger has at most 368 MiB of charged RSS: 368/768 × 1000 + 700 ≈ 1179.
    held = Buffer.alloc(400 * 2 ** 20, 1);
    writeFileSync("/proc/self/oom_score_adj", "1000");
    await deadlineWait(join(directory, "trigger-ready"));
    process.stdout.write(`${JSON.stringify({ path, bucket: "strict-pass", pid: process.pid })}\n`);
    // Its completed row makes this worker idle. The FIFO keeps it alive
    // without allocations until the aggregate chooses it as the victim. The
    // test's handshake owner writes it only to release a victim the aggregate
    // never chose, which then fails by name below.
    readSync(release, released, 0, 1, null);
    closeSync(release);
    throw new Error(`idle victim retained ${held.length} bytes but was released instead of killed`);
  }
  if (path === "idle-trigger") {
    const isolated = Number(process.argv[3]) >= 2;
    // The callback-fault control stops this worker without first writing to
    // the FIFO. Keep the event loop free to handle SIGTERM in that control.
    const interruptible = process.argv[4] === "interruptible-trigger";
    const release = isolated ? undefined : openSync(join(directory, "release-trigger"),
      constants.O_RDWR | (interruptible ? constants.O_NONBLOCK : 0));
    const released = Buffer.alloc(1);
    if (!isolated) {
      writeFileSync(join(directory, "trigger-ready"), "ready");
      await deadlineWait(join(directory, "idle-reported"));
    }
    // Fits alone, but not beside the completed worker's retained allocation.
    held = Buffer.alloc(650 * 2 ** 20, 1);
    // Released by the pool's idle-worker pressure report, or by the test's
    // handshake owner when that report never arrives.
    if (release !== undefined) {
      try {
        if (interruptible) {
          await waitFor("the idle trigger's release FIFO", () => {
            try { return readSync(release, released, 0, 1, null) === 1; }
            catch (error) {
              if ((error as NodeJS.ErrnoException).code === "EAGAIN") return false;
              throw error;
            }
          });
        } else readSync(release, released, 0, 1, null);
      } finally { closeSync(release); }
    }
  }
  if (path === "oom") {
    const result = testProcessResult(compileSync({ memoryCapKb: 96 * 1024 }, "python3", ["-c", "chunks=[]\nwhile True: chunks.append(bytearray(8*1024*1024))"], { encoding: "utf8", timeout: TEST_HANG_MS }), "the fixture allocation to reach its resident cap");
    // The parent must override this non-memory result from the kernel counter.
    process.stdout.write(`${JSON.stringify({ path, bucket: "compiler-result", status: result.status })}\n`);
    continue;
  }
  if (path === "pressure-a" || path === "pressure-b") {
    const isolated = Number(process.argv[3]) >= 2;
    let release: number | undefined;
    const released = Buffer.alloc(1);
    if (!isolated) {
      release = openSync(join(directory, `release-${path}`), constants.O_RDWR);
      writeFileSync(join(directory, `ready-${path}`), "ready");
      await deadlineWait(join(directory, "ready-pressure-a"));
      await deadlineWait(join(directory, "ready-pressure-b"));
    }
    // Identical work in both phases. Only the parallel handshake is absent
    // during isolated replay, when there is deliberately no peer to await.
    held = Buffer.alloc(400 * 2 ** 20, 1);
    if (release !== undefined) {
      try {
        if (readSync(release, released, 0, 1, null) !== 1) throw new Error("pressure fixture was not released");
      } finally { closeSync(release); }
    }
  }
  if (path.startsWith("gate-")) {
    // Says it runs, and ends only once the test lets it.
    writeFileSync(join(directory, `ready-${path}`), "ready");
    await deadlineWait(join(directory, `go-${path}`));
  }
  if (path === "lost") process.exit(17);
  // What waits in the job's memory ledger as this case starts.
  const ledger = path === "probe-ledger" ? { waitingInLedger: readdirSync(join(process.env.NTS_MEMORY_LEDGER!, "waiting")).filter(name => name.endsWith(".json")).length } : {};
  process.stdout.write(`${JSON.stringify({ path, bucket: "strict-pass", pid: process.pid, held: held?.length ?? 0, ...ledger })}\n`);
}
