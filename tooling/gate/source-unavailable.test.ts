import assert from "node:assert/strict";
import test from "node:test";
import {backendExamples} from "../differential/backend-examples.ts";
import {decodeCheck, Outcome} from "../differential/check-report.ts";
import type {DecodedCheck} from "../differential/check-report-types.ts";

const agrees = decodeCheck("legacy", 0, "checked 29 cases across 1 function(s)\nagreed on every case");
const unavailable = {...agrees, outcome: Outcome.UNAVAILABLE, checked: 0, expected: 29, unavailable: 29};
const partial = {...agrees, outcome: Outcome.PARTIAL, checked: 28, expected: 29, declined: 1};
const run = (rows: [string, DecodedCheck][], floor = 1) => {
  const stdout: string[] = [], stderr: string[] = [];
  const result = backendExamples(rows, {backend: "llvm", floor, label: "control", limits: new Map(), sourceRoots: new Map()},
    line => stdout.push(line), line => stderr.push(line));
  return {...result, stdout: stdout.join("\n"), stderr: stderr.join("\n")};
};

test("backend policy separates named unavailable populations from defects and partial coverage", () => {
  const accepted = run([["control", agrees], ["calls", unavailable]]);
  assert.equal(accepted.status, 0);
  assert.match(accepted.stdout, /1 of 1 examples agree/);
  assert.match(accepted.stdout, /1 Node populations measured without compiled bindings/);
  assert.equal(accepted.failures, undefined);
  for (const outcome of [Outcome.DISAGREES, Outcome.ABORTED, Outcome.BACKEND_DECLINED]) {
    const changed = run([["control", agrees], ["calls", {...unavailable, outcome}]]);
    assert.equal(changed.status, 1);
    assert.match(changed.stderr, /not allowed by name: calls/);
    assert.match(changed.stderr, /requires exact agreement/);
  }
  const unknown = run([["control", agrees], ["unexpected", unavailable]]);
  assert.equal(unknown.status, 1);
  assert.match(unknown.stderr, /unrecorded unavailable source bindings: unexpected/);
  const held = run([["control", agrees], ["calls", {...unavailable, outcome: Outcome.NOT_MEASURED}]]);
  assert.equal(held.status, 1);
  assert.match(held.stdout, /could not be measured/);
  const existing: [string, DecodedCheck][] = [["normalize-forms", partial]];
  const improved = run(existing);
  assert.equal(improved.status, 0);
  assert.match(improved.stdout, /normalize-forms.*remove or lower its entry/);
  const fixed = run([["normalize-forms", agrees]]);
  assert.equal(fixed.status, 0);
  assert.match(fixed.stdout, /normalize-forms compares every case now.*remove or lower its entry/);
  const exceeded = run([...existing, ["unexpected", partial]]);
  assert.equal(exceeded.status, 1);
  assert.match(exceeded.stderr, /unexpected lost coverage: 1 runtime declines; no matching allowance/);
  assert.deepEqual(exceeded.failures, [["partial-coverage", "tests/programs/unexpected", "llvm", "runtime_declined", "1"]]);
});

test("a recorded timeout has an identity when the aggregate guards pass", () => {
  const timeout = {stage: "compile", reason: "run-local timing"} as const;
  const timedOut = {...agrees, outcome: Outcome.TIMEOUT, timeout};
  const rows: [string, DecodedCheck][] = [["control", agrees], ["timed", timedOut]];
  const result = run(rows);
  assert.equal(result.status, 1);
  assert.deepEqual(result.failures, [["timeout", "tests/programs/timed", "llvm", "compile"]]);
  const shortfall = run(rows, 2);
  assert.equal(shortfall.status, 1);
  assert.match(shortfall.stderr, /fell from 2 to 1/);
  assert.equal(shortfall.failures, undefined);
  assert.deepEqual(run([...rows, ["new", partial]]).failures, [
    ["timeout", "tests/programs/timed", "llvm", "compile"],
    ["partial-coverage", "tests/programs/new", "llvm", "runtime_declined", "1"],
  ]);
  assert.equal(run([["control", agrees], ["typed-array-aliasing", timedOut]]).failures, undefined);
});

test("a newly compared wrong answer cannot account for a separate floor breach", () => {
  const bare = decodeCheck("legacy", 0, "nothing to check");
  const wrong = decodeCheck("json-v1", 1, JSON.stringify({
    version: 1, status: "disagrees",
    counts: {functions: 1, expected: 1, compared: 1, unavailable: 0, runtime_declined: 0,
      timeouts: 0, approximated: 0, disagreements: 1, aborts: 0},
    oracle: {expected: 1, received: 1, complete: true}, refusals: [], aborts: [], error: null,
    disagreements: [{compiled: "f 0 3", node: "f 0 2"}],
  }));
  const prior: [string, DecodedCheck][] = [["a", agrees], ["b", agrees], ["c", agrees]];
  const first = run([...prior, ["x", wrong]], 3);
  const combined = run([["a", bare], ["b", agrees], ["c", agrees], ["x", wrong]], 3);
  const mismatch = ["disagrees", "tests/programs/x", "llvm", JSON.stringify(["f 0 3", "f 0 2"])];
  assert.equal(run([...prior, ["x", bare]], 3).status, 0);
  assert.equal(first.status, 1);
  assert.deepEqual(first.failures, [mismatch]);
  assert.deepEqual(run([...prior, ["x", wrong], ["new", partial]], 3).failures, [
    mismatch, ["partial-coverage", "tests/programs/new", "llvm", "runtime_declined", "1"],
  ]);
  assert.equal(combined.status, 1);
  assert.equal(combined.completedFailures, 1);
  assert.match(combined.stderr, /fell from 3 to 2/);
  assert.equal(combined.failures, undefined);
  const reverted = run([["a", bare], ["b", agrees], ["c", agrees], ["x", bare]], 3);
  assert.equal(reverted.status, 1);
  assert.match(reverted.stderr, /fell from 3 to 2/);
  assert.equal(reverted.failures, undefined);
});

// A pending fixture (no oracle record yet) reports what its compiled run
// decided alone, at report version 5.
function pendingFixture(runtime_declined: number, extra: {aborts?: string[]; timeouts?: number} = {}): DecodedCheck {
  return decodeCheck("json-v1", 0, JSON.stringify({
    version: 5, status: "pending", counts: null, oracle: null,
    compiled: {functions: 2, expected: 58, unavailable: 0, runtime_declined, timeouts: extra.timeouts ?? 0},
    refusals: [], disagreements: [], aborts: extra.aborts ?? [], incomplete: [], error: null,
  }));
}

test("a pending fixture's runtime declines obey the same named bound as a recorded fixture", () => {
  const control = ["control", agrees] as const;
  assert.equal(run([[...control], ["normalize-forms", pendingFixture(7)]]).status, 0);
  const refused = run([[...control], ["normalize-forms", pendingFixture(8)]]);
  assert.equal(refused.status, 1);
  assert.match(refused.stderr, /normalize-forms lost coverage before its oracle record: 8 runtime declines; #1296 allows 7/);
  assert.match(refused.stdout, /normalize-forms {2}8 runtime declines of 58 compiled cases; not compared with node until recorded/);
  assert.deepEqual(refused.failures, [["partial-coverage", "tests/programs/normalize-forms", "llvm", "runtime_declined", "8"]]);
  const pending = run([[...control], ["normalize-forms", pendingFixture(0)]]);
  assert.equal(pending.status, 0, pending.stderr);
  assert.match(pending.stdout, /1 not compared until the full check records them/);
  // Judged before its record, it never counts toward the agreement floor.
  assert.match(run([["control", agrees], ["new", pendingFixture(7)]]).stdout, /1 of 1 examples agree/);
});

test("a pending fixture's compiled abort or stop fails as a recorded one would", () => {
  const aborted = run([["control", agrees], ["new", pendingFixture(0, {aborts: ["nts: abort: invariant"]})]]);
  assert.equal(aborted.status, 1);
  assert.match(aborted.stderr, /not allowed by name: new/);
  assert.deepEqual(aborted.failures, [["aborted", "tests/programs/new", "llvm", JSON.stringify("nts: abort: invariant")]]);
  const stopped = run([["control", agrees], ["new", pendingFixture(0, {timeouts: 1})]]);
  assert.equal(stopped.status, 1);
  assert.match(stopped.stdout, /could not be measured/);
});
