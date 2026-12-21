// The JavaScript side of the same measurement, kept deliberately parallel to
// benchmarks/common/main.c: same calibration, same best-of-five, same output.
//
// Node strips TypeScript types natively, so a case imports its own `.ts`
// source rather than a hand-maintained JavaScript copy. There is no second
// version of the program to drift.
//
// Every path runs the workload through one loop, runWindow() (runWindowAsync
// for a promised workload): the checksum, the warmup, the timed trials,
// calibration and every counted window. The warmup therefore tiers up the
// very loop that is then timed or counted, and an ahead-of-time compiler of
// this file (ScriptC) is handed one loop rather than one per path, as
// main.cpp's run_window is. Counting mode (tooling/bench/README.md is the
// spec) is selected by NTS_BENCH_COUNT_MODE.
import { closeSync, openSync, readSync, writeSync } from "node:fs";

// The sixty-four bits, not the number's text: `%.17g` and JavaScript's
// shortest round-trip disagree on values like 0.1, and the runner compares
// checksums as strings. (The timed path spells this inline, as it always
// has; the counting paths share this spelling.)
/**
 * The timed path's warmup: this many calls, or TIMED_WARMUP_NS, whichever
 * ends first. Bench.java warms by the same bounds, and the count driver
 * confirms a JIT count's warmup up to this many operations
 * (count-driver.ts, Settling): a count warmed past it is as warm as the
 * timing beside it.
 */
export const TIMED_WARMUP_CALLS = 20000;
export const TIMED_WARMUP_NS = 300_000_000n;

function checksumBits(value) {
  const view = new DataView(new ArrayBuffer(8));
  view.setFloat64(0, value);
  return view.getBigUint64(0).toString(16).padStart(16, "0");
}

function perfCommand(control, acknowledgement, value) {
  writeSync(control, value + "\n");
  const byte = Buffer.alloc(1);
  let message = "";
  while (!message.endsWith("\n")) {
    if (readSync(acknowledgement, byte, 0, 1, null) !== 1) {
      throw new Error("perf control acknowledgement missing");
    }
    message += byte.toString();
  }
  // perf appends a NUL after ack\n; it can prefix the next acknowledgement.
  message = message.replaceAll("\0", "");
  if (message !== "ack\n") {
    throw new Error("unexpected perf acknowledgement: " + JSON.stringify(message));
  }
}

// perf's control and acknowledgement FIFOs, which count mode brackets with.
function perfControl() {
  return {
    control: openSync(process.env.NTS_BENCH_COUNT_CONTROL, "w"),
    acknowledgement: openSync(process.env.NTS_BENCH_COUNT_ACK, "r"),
  };
}

// NTS_BENCH_COUNT_WINDOWS names the windows counted after the one warmup, in
// order: a window named `work...` runs the n operations, every other window
// runs none, on the same path; the one named `work-1`, or else the first work
// window, is the one reported (a primed count's work-0 is not). Unset, one
// unnamed window runs the n operations.
function countWindows() {
  const named = process.env.NTS_BENCH_COUNT_WINDOWS;
  if (named === undefined) return [""];
  if (!/^[a-z0-9-]+(,[a-z0-9-]+)*$/.test(named)) throw new Error("invalid NTS_BENCH_COUNT_WINDOWS: " + named);
  const windows = named.split(",");
  if (!windows.some((name) => name.startsWith("work"))) throw new Error("NTS_BENCH_COUNT_WINDOWS names no work window");
  return windows;
}

// The one loop, spelled once so warmup tiers up the very loop that is then
// timed or counted: a warmup in a different shape would leave that loop to be
// compiled mid-measurement on a TurboFan worker, and its instructions would
// move with scheduling. The sum starts at -0, the exact identity of +, so one
// operation returns run()'s own value.
function runWindow(run, reps) {
  let sink = -0;
  for (let i = 0; i < reps; i++) {
    sink += run();
  }
  return sink;
}

function calibrate(run, checksum) {
  // The timed path's warmup bounds.
  const until = process.hrtime.bigint() + TIMED_WARMUP_NS;
  let warmed = 0;
  while (warmed < TIMED_WARMUP_CALLS && process.hrtime.bigint() < until) {
    runWindow(run, 1);
    warmed++;
  }
  let reps = 1;
  let elapsed = 0;
  let sink = 0;
  for (;;) {
    const start = process.hrtime.bigint();
    sink += runWindow(run, reps);
    elapsed = Number(process.hrtime.bigint() - start);
    if (elapsed >= 20_000_000 || reps >= 50_000_000) break;
    reps = Math.min(reps * 2, 50_000_000);
  }
  if (Number.isNaN(sink)) throw new Error("unreachable");
  process.stderr.write("NTS_BENCH_SINK " + checksumBits(sink) + "\n");
  console.log(JSON.stringify({ checksum: checksumBits(checksum), warmup: warmed, nsPerOp: elapsed / reps, reps }));
}

function count(run, checksum) {
  const n = Number(process.env.NTS_BENCH_COUNT_N);
  const warmed = Number(process.env.NTS_BENCH_COUNT_WARMUP);
  if (!Number.isSafeInteger(n) || n < 0 || !Number.isSafeInteger(warmed) || warmed < 0) {
    throw new Error("fixed counts are required: NTS_BENCH_COUNT_N and NTS_BENCH_COUNT_WARMUP");
  }
  const windows = countWindows();
  // Warm up the loop being counted, outside every window.
  runWindow(run, warmed);
  const { control, acknowledgement } = perfControl();
  let sink = 0;
  let elapsed = 0;
  let reported = false;
  for (const name of windows) {
    // One counted window: perf enables the named event (every event when the
    // name is empty), the loop runs, and perf disables it.
    const counted = name === "" || name.startsWith("work");
    perfCommand(control, acknowledgement, name === "" ? "enable" : "enable " + name);
    const start = process.hrtime.bigint();
    const windowSink = runWindow(run, counted ? n : 0);
    const windowElapsed = Number(process.hrtime.bigint() - start);
    perfCommand(control, acknowledgement, name === "" ? "disable" : "disable " + name);
    if (counted && (!reported || name === "work-1")) {
      sink = windowSink;
      elapsed = windowElapsed;
      reported = true;
    }
  }
  closeSync(control);
  closeSync(acknowledgement);
  if (Number.isNaN(sink)) throw new Error("unreachable");
  console.log(JSON.stringify({
    checksum: checksumBits(checksum),
    warmup: warmed,
    n,
    elapsedNs: elapsed,
    nsPerOp: n === 0 ? 0 : elapsed / n,
    sink,
  }));
}

export function measure(run) {
  const checksum = runWindow(run, 1);

  const mode = process.env.NTS_BENCH_COUNT_MODE;
  if (mode === "calibrate") return calibrate(run, checksum);
  if (mode === "count") return count(run, checksum);
  if (mode !== undefined) throw new Error("unknown NTS_BENCH_COUNT_MODE: " + mode);

  // Let the JIT reach steady state. Timing a cold interpreter would flatter us
  // enormously and mean nothing.
  //
  // Bounded by *time* as well as by count. Twenty thousand iterations is right
  // for a one-microsecond case and absurd for a twenty-millisecond one, where
  // it is eight minutes of warmup for a half-second measurement -- and a
  // benchmark that takes eight minutes to warm up does not get run. A long
  // call tiers up inside itself through on-stack replacement, so it does not
  // need the count anyway.
  const until = process.hrtime.bigint() + TIMED_WARMUP_NS;
  for (let i = 0; i < TIMED_WARMUP_CALLS && process.hrtime.bigint() < until; i++) {
    runWindow(run, 1);
  }

  const probe = process.hrtime.bigint();
  runWindow(run, 1);
  const one = Number(process.hrtime.bigint() - probe);
  let reps = Math.floor(1e8 / Math.max(one, 1));
  reps = Math.min(Math.max(reps, 1), 50_000_000);

  let best = Infinity;
  let sink = 0;
  for (let trial = 0; trial < 5; trial++) {
    const began = process.hrtime.bigint();
    sink += runWindow(run, reps);
    const per = Number(process.hrtime.bigint() - began) / reps;
    if (per < best) {
      best = per;
    }
  }

  if (Number.isNaN(sink)) {
    throw new Error("unreachable");
  }
  process.stderr.write("NTS_BENCH_SINK " + checksumBits(sink) + "\n");
  // The sixty-four bits, not the number's text. See the comment in main.cpp:
  // `%.17g` and JavaScript's shortest round-trip disagree on values like 0.1,
  // and the runner compares checksums as strings.
  const view = new DataView(new ArrayBuffer(8));
  view.setFloat64(0, checksum);
  const bits = view.getBigUint64(0).toString(16).padStart(16, "0");
  process.stdout.write(`${best.toFixed(4)} ${bits}\n`);
}

// A workload that answers `Promise<number>` (tooling/bench's `Answer`): its
// timers, promise jobs and I/O run on the event loop after the call returns,
// so a call is done when its promise settles. These are the loops above,
// spelled again with each call awaited -- the same warmup bounds, calibration,
// best of five and counting bracket -- rather than one loop that asks every
// call whether it was a promise, which would change the synchronous rows'
// timed code. A native column joins the same promise on the libuv host
// (benchmarks/common/settle.c).
async function runWindowAsync(run, reps) {
  let sink = -0;
  for (let i = 0; i < reps; i++) {
    sink += await run();
  }
  return sink;
}

async function calibrateAsync(run, checksum) {
  const until = process.hrtime.bigint() + TIMED_WARMUP_NS;
  let warmed = 0;
  while (warmed < TIMED_WARMUP_CALLS && process.hrtime.bigint() < until) {
    await runWindowAsync(run, 1);
    warmed++;
  }
  let reps = 1;
  let elapsed = 0;
  let sink = 0;
  for (;;) {
    const start = process.hrtime.bigint();
    sink += await runWindowAsync(run, reps);
    elapsed = Number(process.hrtime.bigint() - start);
    if (elapsed >= 20_000_000 || reps >= 50_000_000) break;
    reps = Math.min(reps * 2, 50_000_000);
  }
  if (Number.isNaN(sink)) throw new Error("unreachable");
  process.stderr.write("NTS_BENCH_SINK " + checksumBits(sink) + "\n");
  console.log(JSON.stringify({ checksum: checksumBits(checksum), warmup: warmed, nsPerOp: elapsed / reps, reps }));
}

async function countAsync(run, checksum) {
  const n = Number(process.env.NTS_BENCH_COUNT_N);
  const warmed = Number(process.env.NTS_BENCH_COUNT_WARMUP);
  if (!Number.isSafeInteger(n) || n < 0 || !Number.isSafeInteger(warmed) || warmed < 0) {
    throw new Error("fixed counts are required: NTS_BENCH_COUNT_N and NTS_BENCH_COUNT_WARMUP");
  }
  const windows = countWindows();
  await runWindowAsync(run, warmed);
  const { control, acknowledgement } = perfControl();
  let sink = 0;
  let elapsed = 0;
  let reported = false;
  for (const name of windows) {
    const counted = name === "" || name.startsWith("work");
    perfCommand(control, acknowledgement, name === "" ? "enable" : "enable " + name);
    const start = process.hrtime.bigint();
    const windowSink = await runWindowAsync(run, counted ? n : 0);
    const windowElapsed = Number(process.hrtime.bigint() - start);
    perfCommand(control, acknowledgement, name === "" ? "disable" : "disable " + name);
    if (counted && (!reported || name === "work-1")) {
      sink = windowSink;
      elapsed = windowElapsed;
      reported = true;
    }
  }
  closeSync(control);
  closeSync(acknowledgement);
  if (Number.isNaN(sink)) throw new Error("unreachable");
  console.log(JSON.stringify({
    checksum: checksumBits(checksum),
    warmup: warmed,
    n,
    elapsedNs: elapsed,
    nsPerOp: n === 0 ? 0 : elapsed / n,
    sink,
  }));
}

export async function measureAsync(run) {
  const checksum = await runWindowAsync(run, 1);

  const mode = process.env.NTS_BENCH_COUNT_MODE;
  if (mode === "calibrate") return calibrateAsync(run, checksum);
  if (mode === "count") return countAsync(run, checksum);
  if (mode !== undefined) throw new Error("unknown NTS_BENCH_COUNT_MODE: " + mode);

  const until = process.hrtime.bigint() + TIMED_WARMUP_NS;
  for (let i = 0; i < TIMED_WARMUP_CALLS && process.hrtime.bigint() < until; i++) {
    await runWindowAsync(run, 1);
  }

  const probe = process.hrtime.bigint();
  await runWindowAsync(run, 1);
  const one = Number(process.hrtime.bigint() - probe);
  let reps = Math.floor(1e8 / Math.max(one, 1));
  reps = Math.min(Math.max(reps, 1), 50_000_000);

  let best = Infinity;
  let sink = 0;
  for (let trial = 0; trial < 5; trial++) {
    const began = process.hrtime.bigint();
    sink += await runWindowAsync(run, reps);
    const per = Number(process.hrtime.bigint() - began) / reps;
    if (per < best) {
      best = per;
    }
  }

  if (Number.isNaN(sink)) {
    throw new Error("unreachable");
  }
  process.stderr.write("NTS_BENCH_SINK " + checksumBits(sink) + "\n");
  process.stdout.write(`${best.toFixed(4)} ${checksumBits(checksum)}\n`);
}

// Reload a bit-preserving input through shared atomic storage on every call.
// A cached argv value alone lets an AOT optimizer hoist a pure workload.
const opaqueGate = new Int32Array(new SharedArrayBuffer(4));
const opaqueScratch = new ArrayBuffer(8);
const opaqueFloat = new Float64Array(opaqueScratch);
const opaqueWords = new Int32Array(opaqueScratch);
export function opaqueInput(value) {
  opaqueFloat[0] = value;
  opaqueWords[0] = opaqueWords[0] ^ Atomics.load(opaqueGate, 0);
  return opaqueFloat[0];
}
