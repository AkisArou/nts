// The one-time repair of recorded forecasts (forget-forecasts.ts), over an
// owned line: its log and the histories it names. Nothing here reads the
// machine's line or histories.
import assert from "node:assert/strict";
import { appendFileSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { test, type TestContext } from "node:test";
import { fileURLToPath } from "node:url";
import { appendLog, lineDir, LOG_DIR } from "./live-admission.ts";
import { COST_HISTORY_NAME, readCostHistory, shareHistory, writeCostHistory } from "./step-scheduling.ts";
import { forecastMarks, forget, forgottenRows, ForgetRefusal, listing } from "./forget-forecasts.ts";
import { fixtureEnvironment } from "./test-environment.ts";
import { ownMemory } from "./test-memory.ts";
import { testScratch } from "./test-scratch.ts";
import { spawnTest } from "./test-wait.ts";

const GiB = 2 ** 30, MACHINE = 16 * GiB;
const COMMAND = fileURLToPath(new URL("./forget-forecasts.ts", import.meta.url));

/** An owned line whose log holds two jobs' forecast misses, and two histories it names. */
function fixture(t: TestContext) {
  const root = testScratch(t, "forget-forecasts");
  const memory = ownMemory(join(root, "memory"), { availableKiB: 8 * 1024 * 1024, totalKiB: MACHINE / 1024 });
  const line = lineDir(memory);
  const miss = (id: string, key: string, peak: number) =>
    appendLog(line, { kind: "nested-forecast-miss", id, key, what: `${key} wrapper`, excess_bytes: GiB, peak_bytes: peak, at: "2026-12-25T18:33:44.000Z" });
  // One job's misses rise to its high-water mark, which it recorded; the lower marks were never recorded.
  miss("a.1", "hir-compare", 5 * GiB + 1);
  miss("a.1", "hir-compare", 9 * GiB + 3);
  miss("b.1", "local-gate", 12 * GiB + 7);
  appendLog(line, { kind: "nested-forecast-miss", id: "e.1", key: "local-gate", what: "a script\nwith\ttabs", excess_bytes: GiB, peak_bytes: 13 * GiB, at: "2026-12-25T18:40:00.000Z" });
  appendLog(line, { kind: "start", id: "c.1", what: "unrelated start", at: "2026-12-25T18:41:00.000Z" });
  const tree = (name: string, jobs: { key: string; peak: number }[]) => {
    const file = join(root, name, "gate-costs", COST_HISTORY_NAME);
    mkdirSync(join(root, name), { recursive: true });
    assert.equal(writeCostHistory(file, { jobs, steps: [{ name: "format", memory: { unit: "step", peak: GiB } }] }), undefined);
    assert.equal(shareHistory(line, file), undefined);
    return file;
  };
  const one = tree("pool-1", [
    { key: "hir-compare", peak: GiB },             // (b) a sample of the same key: kept
    { key: "hir-compare", peak: 9 * GiB + 3 },     // (a) the recorded forecast: removed
    { key: "hir-compare", peak: 5 * GiB + 1 },     // a lower mark of the same job, never recorded by it: kept
    { key: "hir-compare", peak: 40 * GiB },        // (c) above MemTotal: removed
  ]);
  const two = tree("pool-2", [
    { key: "native-counts", peak: 12 * GiB + 7 },  // (d) another key's mark: kept
    { key: "local-gate", peak: 12 * GiB + 7 },     // its own key's mark: removed
    { key: "local-gate", peak: 13 * GiB },         // a mark whose job description has lines: one listed row
  ]);
  return { root, memory, line, one, two };
}

test("the dry run lists recorded forecasts and impossible rows, and changes nothing", t => {
  const { memory, line, one, two } = fixture(t);
  const before = [one, two].map(file => readFileSync(file, "utf8"));
  const rows = forgottenRows(line, forecastMarks(line), MACHINE);
  assert.deepEqual(rows.map(({ history, key, index, peak }) => [history, key, index, peak]), [
    [one, "hir-compare", 1, 9 * GiB + 3],
    [one, "hir-compare", 3, 40 * GiB],
    [two, "local-gate", 0, 12 * GiB + 7],
    [two, "local-gate", 1, 13 * GiB],
  ]);
  assert.equal(rows[3]!.reason, 'forecast of e.1 at 2026-12-25T18:40:00.000Z: "a script\\nwith\\ttabs"');
  assert.equal(rows[0]!.reason, 'forecast of a.1 at 2026-12-25T18:33:44.000Z: "hir-compare wrapper"');
  assert.equal(rows[1]!.reason, `above the machine's ${MACHINE} B`);
  const shown = spawnTest(process.execPath, [COMMAND], { env: fixtureEnvironment(t, memory), encoding: "utf8" });
  assert.equal(shown.status, 0, shown.stderr);
  const list = listing(rows);
  assert.equal(list.text.split("\n").length, 5, "one line per row");
  assert.equal(shown.stdout, `${list.text}4 row(s), machine ${MACHINE} B, list sha256 ${list.sha256}\n`);
  assert.deepEqual([one, two].map(file => readFileSync(file, "utf8")), before, "(e) the dry run wrote nothing");
  assert.deepEqual(readdirSync(line).includes("receipts"), false);
});

test("--apply removes exactly the reviewed list under each history's lock, keeps every other row, and writes a receipt", t => {
  const { memory, line, one, two } = fixture(t);
  const env = fixtureEnvironment(t, memory);
  const stale = spawnTest(process.execPath, [COMMAND, "--apply", "0".repeat(64)], { env, encoding: "utf8" });
  assert.equal(stale.status, 2);
  assert.match(stale.stderr, /the list is not the one reviewed .*; nothing removed/);
  const { sha256 } = listing(forgottenRows(line, forecastMarks(line), MACHINE));
  const applied = spawnTest(process.execPath, [COMMAND, "--apply", sha256], { env, encoding: "utf8" });
  assert.equal(applied.status, 0, applied.stderr);
  assert.match(applied.stdout, /removed 4 of 4 row\(s\); receipt /);
  const peaks = (file: string, key: string) => readCostHistory(file).jobs.get(key)?.observations.map(row => row.peak);
  assert.deepEqual(peaks(one, "hir-compare"), [GiB, 5 * GiB + 1], "(a) and (c) removed, (b) kept");
  assert.deepEqual(peaks(two, "native-counts"), [12 * GiB + 7], "(d) another key's mark is kept");
  assert.equal(peaks(two, "local-gate"), undefined, "a key left with no peak leaves the history");
  assert.equal(readCostHistory(one).steps.get("format")?.memory?.peaks[0], GiB, "step rows are kept");
  const [receipt] = readdirSync(join(line, "receipts"));
  const written = JSON.parse(readFileSync(join(line, "receipts", receipt!), "utf8"));
  assert.equal(written.list_sha256, sha256);
  assert.deepEqual(written.removed.map((row: { key: string; peak: number }) => [row.key, row.peak]),
    [["hir-compare", 9 * GiB + 3], ["hir-compare", 40 * GiB], ["local-gate", 12 * GiB + 7], ["local-gate", 13 * GiB]]);
  assert.deepEqual(written.refused, []);
  // Run again: nothing is left to remove.
  assert.deepEqual(forgottenRows(line, forecastMarks(line), MACHINE), []);
  assert.deepEqual(forget([]), { removed: [], refused: [] });
});

test("a missing or malformed log refuses, and nothing is removed", t => {
  const { memory, line, one } = fixture(t);
  const before = readFileSync(one, "utf8");
  const day = join(line, LOG_DIR, "2026-12-25.jsonl");
  appendFileSync(day, "{\"version\":1,\"kind\":\"nested-forecast-miss\",\"id\":\"d.1\",\"at\":\"x\",\"peak_bytes\":5}\n");
  assert.throws(() => forecastMarks(line), (error: Error) => error instanceof ForgetRefusal && /2026-12-25\.jsonl:6: a nested-forecast-miss record without its id, key and bytes/.test(error.message));
  writeFileSync(day, "{\"version\":1,\"kind\":\"start\"\n");
  const refused = spawnTest(process.execPath, [COMMAND], { env: fixtureEnvironment(t, memory), encoding: "utf8" });
  assert.equal(refused.status, 2);
  assert.match(refused.stderr, /2026-12-25\.jsonl:1 is not JSON; nothing removed/);
  assert.equal(readFileSync(one, "utf8"), before);
  const empty = testScratch(t, "forget-forecasts-no-log");
  assert.throws(() => forecastMarks(empty), (error: Error) => error instanceof ForgetRefusal && /is missing/.test(error.message));
});
