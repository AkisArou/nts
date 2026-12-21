// node --test tooling/full-check/culprit.test.ts
//
// The culprit search over synthetic histories: bisection finds the first red
// commit wherever it is, a known culprit is taken out of the commits before
// its revert, and a red that does not repeat reverts nothing.
import {censusReport, recordedCensus} from "./census-log-fixture.ts";
import {censusFailureIdentity, interopFailureIdentity, readFailureIdentities, readUnmeasuredSubjects, SUBJECT_IDENTITY_STEPS} from "./measure.ts";
import {readProfileBaseline} from "../census/profile-refusal-pairs.ts";
import {censusCpuTimeout} from "../census/attempt262.ts";
import assert from "node:assert/strict";
import {mkdirSync, readFileSync, writeFileSync} from "node:fs";
import {join} from "node:path";
import {fileURLToPath} from "node:url";
import { test, type TestContext } from "node:test";
import {copyModuleClosure} from "../gate/module-closure-fixture.ts";
import {failureIdentityFrame} from "../gate/failure-identity.ts";
import {backendExamples} from "../differential/backend-examples.ts";
import {decodeCheck} from "../differential/check-report.ts";
import {comparisonFailureFrame} from "../differential/comparison-failures.ts";
import type {DecodedCheck} from "../differential/check-report-types.ts";
import {fileInput, fixtureInput} from "../gate/reader-inputs/main.ts";
import {fixtureEnvironment} from "../gate/test-environment.ts";
import {testScratch} from "../gate/test-scratch.ts";
import {spawnTest} from "../gate/test-wait.ts";
import { aim, aimedAt, blockerFailures, rejudge, bisect, nextProbe, changedCountInputs, countInstrumentAt, countInstrumentKey, countProbeKey, probeInstruments, reachesAny, search as searchAtMain, takenOut, type CountProbeIdentity, type Main, type Measure, type Probe, type SearchInput } from "./culprit.ts";
import { assertFramedSearch, elevenTwentySix, interopLog, twoInteropFailures, GOOD, STEPS, undeclaredReader, type History } from "./culprit-history-fixture.ts";
import {Git} from "./git.ts";

test("blockers identify the failing fixtures only when the detailed log accounts for every unexpected outcome", () => {
  const rows = "  REGRESSED   guard-b: emits a wrapper\n  CHANGED     refusal-a: refuses differently\n" +
    "  FIXED       refusal-c: no longer refuses\n  FIXED       refusal-d: no longer refuses\n  DID NOT LINK    addon-e: emitted C does not link\n";
  assert.deepEqual(blockerFailures(rows + "  6 fixture(s), 1 as expected, 5 needing a person\n"),
    { failed: ["guard-b", "refusal-a"], unmeasured: ["addon-e"] });
  assert.equal(blockerFailures(rows + "  6 fixture(s), 0 as expected, 6 needing a person\n"), undefined);
  assert.equal(blockerFailures(rows), undefined);
});

for (const parent of ["passes", "covered fixture unmeasured", "active fixture unmeasured"] as const) test(`a blockers boundary scopes history and fresh parent proof (${parent})`, () => {
  const [covered, active] = ["export-alias-identity", "a-namespace-ambient-ordinary-keys-require-matching-suppliers"];
  const candidates = ["C", "P", "E", "B", "D"], steps = ["blockers"];
  const targets = { blockers: [covered, active] };
  const failedHere: Record<string, string[]> = { C: [covered], E: [covered, active], B: [active], D: [covered, active] };
  const unmeasured = parent === "passes" ? [] : [parent === "covered fixture unmeasured" ? covered : active];
  const requests: Parameters<Measure>[] = [];
  const result = search({ good: "G", candidates, steps, failures: targets, targets, pending: [], reverted: new Map(),
    greenBoundaries: [{ commit: "B", run: "green-at-B", coverage: { blockers: [covered] } }] }, (base, reverts, requested, fresh) => {
    requests.push([base, reverts, requested, fresh]);
    const failures = failedHere[base] ?? [];
    const unrun = base === "P" ? unmeasured : [];
    const failed = failures.length || unrun.length ? requested : [];
    return { base, reverts, steps: requested, run: `probe-${base}`, verdict: failed.length ? "red" : "green", failed,
      failures: { blockers: failures }, unmeasuredSubjects: { blockers: unrun } };
  }, { commit: () => "D", reaches: () => true });
  if (parent === "active fixture unmeasured") {
    assert.equal(result.kind, "ambiguous");
    return;
  }
  assert.equal(result.kind, "culprit");
  assert.equal(result.commit, "E");
  assert.deepEqual(result.failures, { blockers: [active] });
  assert.ok(requests.some(([base, , , fresh]) => base === "P" && fresh), "the parent was proved afresh");
});

test("a culprit's native counts use the controller instrument while tooling tests the candidate", () => {
  const steps = ["tooling", "native-counts", "llvm"];
  const controller = "a".repeat(40);
  assert.deepEqual(probeInstruments(steps, controller), { candidate: ["tooling", "llvm"], counts: ["native-counts"] });
  assert.deepEqual(probeInstruments(steps, undefined), { candidate: steps, counts: [] });
});

test("the count instrument declares comparison, snapshot and approval inputs independently of compile outcomes", t => {
  const root = fileURLToPath(new URL("../..", import.meta.url));
  const git = new Git(root, fixtureEnvironment(t));
  const instrument = countInstrumentAt(git, git.run(["rev-parse", "HEAD"]), root);
  const files = new Set(instrument.files.map(([path]) => path));
  for (const path of ["tooling/bench/native-counts.ts", "tooling/bench/count-driver.ts", "tooling/records/native-counts.ts",
    "tooling/records/native-count-acceptances.json", "results/benchmarks/count-bands.json"])
    assert.ok(files.has(path), `count closure is missing ${path}`);
  for (const backend of ["c", "jvm", "llvm"]) {
    const path = `results/benchmarks/${backend}/outcomes.tsv`;
    assert.ok(!files.has(path), `count closure includes compile outcomes at ${path}`);
  }
});

test("count keys bind the declared input blobs, recipe, snapshot and approvals", () => {
  const original: CountProbeIdentity = { instrument: { files: [["a.ts", "first"], ["b.ts", "second"]], buildRecipe: "recipe" },
    snapshot: "verified", approvals: "approved" };
  const key = ({ instrument, snapshot, approvals }: CountProbeIdentity) => countProbeKey(countInstrumentKey(instrument), snapshot, approvals);
  const cases: [CountProbeIdentity, string][] = [
    [{ ...original, instrument: { ...original.instrument, files: [["b.ts", "changed"]] } }, "count instrument input a.ts changed"],
    [{ ...original, instrument: { ...original.instrument, buildRecipe: "another recipe" } }, "count build recipe tooling/gate/build.ts changed"],
    [{ ...original, snapshot: "reseeded" }, "verified count snapshot changed"],
    [{ ...original, approvals: "new policy" }, "count approval policy changed"],
  ];
  assert.deepEqual(changedCountInputs(original, structuredClone(original)), []);
  for (const [changed, reason] of cases) {
    assert.notEqual(key(original), key(changed));
    assert.deepEqual(changedCountInputs(original, changed), [reason]);
  }
});

/** Existing histories keep main at their tip unless a control moves it. */
function search(input: SearchInput, measure: Measure, main: Omit<Main, "range" | "reach"> & Partial<Pick<Main, "range" | "reach">> = {
  commit: () => input.candidates.at(-1) ?? input.good,
  reaches: () => true,
}) {
  return searchAtMain(input, measure, {
    range: (_good, tip) => ({ candidates: input.candidates.includes(tip) ? input.candidates.slice(0, input.candidates.indexOf(tip) + 1) : [...input.candidates, tip], reverted: input.reverted }),
    reach: (_good, commits) => commits.map(() => null),
    ...main,
  });
}

test("bisection finds the first red commit of every history, in logarithmic probes", () => {
  for (let n = 1; n <= 40; n++) {
    for (let first = 0; first < n; first++) {
      let probes = 0;
      const found = bisect(n, index => { probes++; assert.ok(index < n - 1, "the tip is known red"); return index >= first ? "red" : "green"; });
      assert.deepEqual(found, { culprit: first }, `n=${n} first=${first}`);
      assert.ok(probes <= Math.ceil(Math.log2(n)), `n=${n} first=${first}: ${probes} probes`);
    }
  }
});

test("a candidate that cannot be measured is skipped, and a culprit hidden among skips is a range", () => {
  // 0..9, first red at 6; 4 cannot be measured, and a neighbour is taken instead.
  assert.deepEqual(bisect(10, i => i === 4 ? "skip" : i >= 6 ? "red" : "green"), { culprit: 6 });
  // First red at 6 and 5 cannot be measured: 4 is green and 6 red, so it is 5 or 6.
  assert.deepEqual(bisect(10, i => i === 5 ? "skip" : i >= 6 ? "red" : "green"), { range: [5, 6] });
  // Nothing measurable: the whole range.
  assert.deepEqual(bisect(4, () => "skip"), { range: [0, 3] });
});

test("a run of unmeasurable commits costs a logarithmic number of probes, each probed once", () => {
  // 1009 candidates whose step cannot be measured at 428..600 (an instrument
  // broken at one commit and mended at a later one), as the 12-14 rust-inputs search.
  const n = 1009, unmeasurable = (i: number) => i >= 428 && i <= 600;
  for (const first of [50, 427, 450, 600, 601, 900]) {
    const probed: number[] = [];
    const found = bisect(n, i => { probed.push(i); return unmeasurable(i) ? "skip" : i >= first ? "red" : "green"; });
    assert.deepEqual([...new Set(probed)], probed, `first red ${first}: each index once`);
    assert.ok(probed.length <= 3 * Math.ceil(Math.log2(n)), `first red ${first}: ${probed.length} probes`);
    if (unmeasurable(first) || first === 601) {
      // Hidden in the block, or just past it: the range from the block's first commit to the first red.
      assert.deepEqual(found, { range: [428, 601] }, `first red ${first}`);
    } else assert.deepEqual(found, { culprit: first }, `first red ${first}`);
  }
  // With nothing skipped the choice is the middle, as it always was.
  assert.equal(nextProbe(-1, 9, new Set()), 4);
  assert.equal(nextProbe(-1, 10, new Set()), 4);
  assert.equal(nextProbe(3, 5, new Set()), 4);
  assert.equal(nextProbe(3, 4, new Set()), undefined);
  // A skipped block: the middle of the larger gap beside it, and nothing once both gaps are empty.
  assert.equal(nextProbe(-1, 9, new Set([4])), 1);
  assert.equal(nextProbe(1, 9, new Set([4])), 6);
  assert.equal(nextProbe(3, 5, new Set([4])), undefined);
  assert.equal(nextProbe(3, 9, new Set([1, 4, 6])), 7, "a skip outside the bounds is no part of the block");
});

/**
 * A line of commits c0..c(n-1), some of which break a step. A composition is
 * red on a step when a breaker at or before its base is not taken out.
 */
function model(n: number, breakers: Record<number, string[]>, options: { flakyOnce?: string; unrepeatable?: number } = {}) {
  const candidates = Array.from({ length: n }, (_, i) => `c${i}`.padEnd(40, "f"));
  assert.equal(new Set(candidates).size, n, "every synthetic commit has a distinct identity");
  const index = (sha: string) => candidates.indexOf(sha);
  const calls: { base: number; reverts: number[]; fresh: boolean }[] = [];
  let flaky = options.flakyOnce;
  const measure: Measure = (base, reverts, steps, fresh): Probe => {
    const i = index(base), out = reverts.map(index);
    calls.push({ base: i, reverts: out, fresh });
    const failed = steps.filter(step => Object.entries(breakers).some(([at, broken]) => Number(at) <= i && !out.includes(Number(at)) && broken.includes(step)));
    if (flaky && fresh && failed.includes(flaky)) { failed.splice(failed.indexOf(flaky), 1); flaky = undefined; }
    if (options.unrepeatable === i && fresh) failed.length = 0;
    return { base, reverts, steps, verdict: failed.length ? "red" : "green", failed, failures: Object.fromEntries(failed.map(step => [step, [`${step}: case-a`]])), run: `run-${calls.length}` };
  };
  const input = (steps: string[], pending: number[] = [], reverted: [number, number][] = []): SearchInput => ({
    good: "g".repeat(40), candidates, steps, failures: Object.fromEntries(steps.map(step => [step, [`${step}: case-a`]])),
    pending: pending.map(i => candidates[i]!),
    reverted: new Map(reverted.map(([culprit, revert]) => [candidates[culprit]!, candidates[revert]!])),
  });
  return { candidates, measure, calls, input };
}

test("the search confirms the tip, finds the first red commit and proves it against its parent", () => {
  const m = model(12, { 4: ["tests"] });
  const result = search(m.input(["tests"]), m.measure);
  assert.equal(result.kind, "culprit");
  assert.equal(result.kind === "culprit" && result.commit, m.candidates[4]);
  assert.deepEqual(m.calls[0], { base: 11, reverts: [], fresh: true }, "the tip first, measured again");
  assert.ok(m.calls.slice(1, -2).every(call => !call.fresh), "bisection may reuse evidence");
  assert.deepEqual(m.calls.slice(-2), [{ base: 4, reverts: [], fresh: true }, { base: 3, reverts: [], fresh: true }],
    "the proof: red at the culprit and green at its first parent, both fresh");
  assert.ok(m.calls.length <= 3 + Math.ceil(Math.log2(12)), `${m.calls.length} probes`);
});

test("a known culprit is taken out, so the one it hid is found next", () => {
  const m = model(10, { 2: ["tests"], 6: ["tests"] });
  const first = search(m.input(["tests"]), m.measure);
  assert.equal(first.kind === "culprit" && first.commit, m.candidates[2]);
  // c2's revert is submitted and not landed: it is taken out from c2 on.
  const second = search(m.input(["tests"], [2]), m.measure);
  assert.equal(second.kind === "culprit" && second.commit, m.candidates[6]);
  // Both pending: the red is explained, nothing new to revert.
  assert.equal(search(m.input(["tests"], [2, 6]), m.measure).kind, "explained");
  // c2's revert landed at c4: from c4 on the history takes it out itself.
  const landed = model(10, { 2: ["tests"], 6: ["tests"] });
  const breakersAfterRevert = (base: string, reverts: string[], steps: string[], fresh: boolean) => {
    const i = landed.candidates.indexOf(base);
    // At and after the revert (c4), c2's change is gone from the tree.
    return landed.measure(base, i >= 4 ? [...reverts, landed.candidates[2]!] : reverts, steps, fresh);
  };
  const third = search(landed.input(["tests"], [], [[2, 4]]), breakersAfterRevert);
  assert.equal(third.kind === "culprit" && third.commit, landed.candidates[6]);
  assert.ok(landed.calls.every(call => call.base < 2 || call.base >= 4 || call.reverts.includes(2)), "c2..c3 are only measured with c2 taken out");
});

test("culprits are taken out from where they are found until their revert", () => {
  const m = model(8, {});
  const input = m.input(["tests"], [5], [[1, 3]]);
  assert.deepEqual(takenOut(input, 0), []);
  assert.deepEqual(takenOut(input, 1), [m.candidates[1]]);
  assert.deepEqual(takenOut(input, 2), [m.candidates[1]]);
  assert.deepEqual(takenOut(input, 3), [], "the revert itself takes c1 out");
  assert.deepEqual(takenOut(input, 5), [m.candidates[5]]);
  assert.deepEqual(takenOut(input, 7), [m.candidates[5]]);
});

test("a red that does not repeat reverts nothing", () => {
  const flaky = model(6, {}, { flakyOnce: "tests" });
  // Nothing breaks tests: the tip's re-measurement is green.
  assert.equal(search(flaky.input(["tests"]), flaky.measure).kind, "flaky");
  const once = model(9, { 3: ["tests"] }, { unrepeatable: 3 });
  const result = search(once.input(["tests"]), once.measure);
  assert.equal(result.kind, "held");
  assert.match(result.kind === "held" ? result.reason : "", /red once and green when measured again/);
});

test("a last green commit that is red now holds the search: the machine, not a commit", () => {
  // The world broke: every commit, the last green one included, is red now.
  const m = model(8, {});
  let calls = 0;
  const measure: Measure = (base, reverts, steps) => { calls++; return { base, reverts, steps, verdict: "red", failed: steps, failures: { tests: ["tests: case-a"] }, run: `world-${calls}` }; };
  const result = search(m.input(["tests"]), measure);
  assert.equal(result.kind, "held");
  assert.match(result.kind === "held" ? result.reason : "", /is red now too: not a commit's doing/);
  assert.ok(calls <= 3 + Math.ceil(Math.log2(8)), `${calls} probes`);
});

test("only the steps that stayed red are searched; the others are reported flaky", () => {
  const m = model(6, { 2: ["tests"] }, {});
  const result = search(m.input(["tests", "clippy"]), m.measure);
  assert.equal(result.kind, "culprit");
  if (result.kind !== "culprit") return;
  assert.deepEqual(result.failed, ["tests"]);
  assert.deepEqual(result.flaky, ["clippy"]);
});

test("the tip itself can be the culprit, and an empty range holds", () => {
  const m = model(3, { 2: ["tests"] });
  const result = search(m.input(["tests"]), m.measure);
  assert.equal(result.kind === "culprit" && result.commit, m.candidates[2]);
  assert.equal(search({ good: "g".repeat(40), candidates: [], steps: ["tests"], pending: [], reverted: new Map() }, m.measure).kind, "held");
});


test("newest main is probed with known culprits left in, and a fix ends the search", () => {
  const m = model(8, { 2: ["tests"] }), latest = "f".repeat(40);
  const calls: Probe[] = [];
  const result = search(m.input(["tests"], [2]), (base, reverts, steps, fresh) => {
    const p = base === latest
      ? { base, reverts, steps, verdict: "green" as const, failed: [], run: "fix-probe" }
      : m.measure(base, reverts, steps, fresh);
    calls.push(p); return p;
  }, { commit: () => latest, reaches: () => false });
  assert.equal(result.kind, "fixed-forward");
  assert.deepEqual(calls.map(p => [p.base, p.reverts]), [[latest, []]]);
  assert.deepEqual(result.main, { commit: latest, through: latest, run: "fix-probe" });
});

test("a partial fix searches only the steps still red on newest main", () => {
  const m = model(8, { 2: ["tests"], 5: ["clippy"] }), latest = "f".repeat(40);
  const result = search(m.input(["tests", "clippy"]), (base, reverts, steps, fresh) => base === latest
    ? { base, reverts, steps, verdict: "red", failed: ["clippy"], run: "partial-fix" }
    : m.measure(base, reverts, steps, fresh),
  { commit: () => latest, reaches: () => false });
  assert.equal(result.kind === "culprit" && result.commit, m.candidates[5]);
  assert.deepEqual(result.kind === "culprit" && result.failed, ["clippy"]);
  assert.deepEqual(result.kind === "culprit" && result.fixed, ["tests"]);
  assert.deepEqual(result.kind === "culprit" && result.flaky, []);
  assert.ok(result.probes.slice(1).every(p => p.steps.join() === "clippy"));
});

test("a failed step without its targeted identity cannot look fixed alongside another red", () => {
  const m = model(8, { 2: ["tests", "clippy"] }), latest = "f".repeat(40);
  const input = { ...m.input(["tests", "clippy"]), targets: { tests: ["tests: case-a"] } };
  const result = search(input, (base, reverts, steps, fresh) => base === latest
    ? { base, reverts, steps, verdict: "red", failed: steps, run: "missing tests identity" }
    : m.measure(base, reverts, steps, fresh), { commit: () => latest, reaches: () => false });
  assert.equal(result.kind === "culprit" && result.commit, m.candidates[2], "the measured clippy red is still attributed");
  assert.deepEqual(result.kind === "culprit" && result.failed, ["clippy"]);
  assert.match(result.kind === "culprit" ? result.note ?? "" : "", /no failure identity for tests.*tests waits for the next run/);
  assert.ok(result.kind === "culprit" && !result.fixed?.includes("tests") && !result.flaky.includes("tests"), "tests is neither fixed nor flaky");
});

// The 12-04 wide run: rust-inputs had no verdict (INSTRUMENT) at newest main
// beside measured reds, and held the search for all of them (#1380).
for (const moved of [false, true]) test(`a step newest main left unmeasured waits while the measured red step is attributed${moved ? " on a newer main" : ""}`, () => {
  const m = model(10, { 3: ["rust-inputs"], 5: ["interop"] }), steps = ["rust-inputs", "interop"];
  const input = { ...m.input(steps), candidates: m.candidates.slice(0, moved ? 8 : 10), targets: { interop: ["interop: case-a"] } };
  const start = m.candidates[9]!;
  const result = search(input, (base, reverts, requested, fresh) => {
    const p = m.measure(base, reverts, requested, fresh);
    if (base !== start || !requested.includes("rust-inputs")) return p;
    return { ...p, failed: ["interop"], unmeasured: ["rust-inputs"], failures: { interop: p.failures!.interop! } };
  }, { commit: () => start, reaches: () => true });
  assert.equal(result.kind, "culprit", result.kind === "held" ? result.reason : result.kind);
  if (result.kind !== "culprit") return;
  assert.equal(result.commit, m.candidates[5]);
  assert.deepEqual(result.failed, ["interop"]);
  assert.deepEqual(result.failures, { interop: ["interop: case-a"] }, "the proof carries the identity the search is aimed at");
  assert.deepEqual(result.probes.slice(-2).map(p => [p.base, p.steps, p.verdict]), [[m.candidates[5], ["interop"], "red"], [m.candidates[4], ["interop"], "green"]]);
  assert.deepEqual(m.calls.slice(-2).map(call => call.fresh), [true, true], "red at the culprit and green at its parent, both fresh");
  assert.match(result.note ?? "", /newest main c9f+ could not be measured: no verdict for rust-inputs; rust-inputs waits for the next run/);
  // Waiting means measured again: it is neither cleared nor recorded green, so the next run still targets it.
  assert.ok(!result.fixed?.includes("rust-inputs") && !result.flaky.includes("rust-inputs"));
  assert.ok(result.probes.every(p => !p.steps.includes("rust-inputs") || p.base === start && p.verdict === "red" && !p.failed.includes("rust-inputs")));
  assert.equal(result.range?.tip, start);
});

for (const repeats of [true, false]) test(`a changed identity outranks missing aimed detail when the original red ${repeats ? "repeats" : "clears"}`, () => {
  const steps = ["tests", "gate-inputs"];
  const m = model(8, repeats ? { 2: steps } : {}), red = m.candidates.at(-1)!, latest = "f".repeat(40);
  const failures = { tests: ["tests: standing", "tests: aimed"], "gate-inputs": ["old/path.ts"] };
  const aimed = aim(steps, failures, [{ commit: "standing", steps: ["tests"], failures: { tests: ["tests: standing"] } }], SUBJECT_IDENTITY_STEPS);
  const result = search({ ...m.input(aimed.steps), failures, targets: aimed.targets }, (base, reverts, requested, fresh) => {
    assert.equal(fresh, true);
    if (base === latest) return { base, reverts, steps: requested, verdict: "red", failed: requested,
      failures: { "gate-inputs": ["new/path.ts"] }, run: "newest" };
    const p = m.measure(base, reverts, requested, fresh);
    return p.verdict === "red" ? { ...p, failures } : p;
  }, { commit: () => latest, reaches: () => true, range: () => { throw Error("the changed identity cannot extend the range"); } });
  assert.deepEqual(result.probes.map(p => [p.base, p.steps]), [[latest, steps], [red, steps]]);
  if (repeats) {
    assert.equal(result.kind, "held");
    assert.match(result.reason, /changed the failure identity for gate-inputs: old .*old\/path\.ts.*current .*new\/path\.ts/);
  } else {
    assert.equal(result.kind, "flaky");
    assert.deepEqual(result.steps, steps);
  }
});

test("newest main distinguishes a standing red from a changed targeted failure", () => {
  for (const changed of [false, true]) {
    const m = model(8, { 2: ["tests"] }), latest = "f".repeat(40);
    const input = { ...m.input(["tests"]), failures: { tests: ["tests: standing", "tests: case-a"] }, targets: { tests: ["tests: case-a"] } };
    const result = search(input, (base, reverts, steps, fresh) => base === latest
      ? { base, reverts, steps, verdict: "red", failed: steps, failures: { tests: ["tests: standing", ...(changed ? ["tests: case-b"] : [])] }, run: "newest" }
      : m.measure(base, reverts, steps, fresh), { commit: () => latest, reaches: () => false });
    if (changed) {
      assert.equal(result.kind, "held");
      assert.match(result.reason, /newest main changed the failure identity for tests/);
    } else {
      assert.equal(result.kind, "fixed-forward");
      assert.deepEqual(result.probes.map(p => p.base), [latest]);
    }
  }
});

test("a landing during every probe preserves the pinned range and the full proof", () => {
  const run = (moving: boolean) => {
    const steps = ["tests", "clippy"];
    const m = model(32, { 2: steps, 9: steps });
    const input = { ...m.input(steps, [2]), candidates: m.candidates.slice(0, 16) };
    const pinned = input.candidates.at(-1)!;
    const requests: Parameters<Measure>[] = [];
    let tip = pinned, moves = 0;
    const result = search(input, (base, reverts, requested, fresh) => {
      requests.push([base, [...reverts], [...requested], fresh]);
      const probe = m.measure(base, reverts, requested, fresh);
      if (moving) {
        assert.ok(moves < 16, "enough scheduled landings for every probe");
        tip = m.candidates[16 + moves++]!;
      }
      return probe;
    }, { commit: () => tip, reaches: () => true, range: (_good, end) => ({
      candidates: m.candidates.slice(0, m.candidates.indexOf(end) + 1), reverted: new Map(),
    }) });
    assert.equal(result.kind, "culprit", result.kind === "held" ? result.reason : "the pinned search proves a culprit");
    assert.equal(result.commit, m.candidates[9]);
    assert.deepEqual(result.failed, steps);
    assert.deepEqual(result.range, { tip: pinned, candidates: 16 });
    assert.equal(result.main?.through, pinned);
    assert.equal(moves, moving ? requests.length : 0);
    assert.ok(requests.some(([, reverts]) => reverts.includes(m.candidates[2]!)), "the search probes a clean line");
    return requests;
  };
  assert.deepEqual(run(true), run(false), "movement cannot add or change a probe request");
});

for (const fixed of [true, false]) {
  test(`a green pinned tip ends the moving-main search as ${fixed ? "fixed forward" : "flaky"}`, () => {
    const m = model(8, {}), pinned = m.candidates.at(-1)!;
    const input = m.input(["tests"]);
    if (fixed) input.candidates = input.candidates.slice(0, -1);
    let tip = pinned;
    const requests: Parameters<Measure>[] = [];
    const result = search(input, (base, reverts, steps, fresh) => {
      requests.push([base, reverts, steps, fresh]);
      tip = "later";
      return m.measure(base, reverts, steps, fresh);
    }, { commit: () => tip, reaches: () => true });
    assert.deepEqual(requests, [[pinned, [], ["tests"], true]]);
    assert.equal(result.kind, fixed ? "fixed-forward" : "flaky");
    assert.deepEqual(result.main, { commit: pinned, through: pinned, run: "run-1" });
  });
}

test("a non-extension at search entry holds instead of naming an old culprit", () => {
  const m = model(8, { 2: ["tests"] }), rewrite = "rewrite";
  const result = search(m.input(["tests"]), (base, reverts, steps, fresh) =>
    base === rewrite ? { base, reverts, steps, verdict: "red", failed: steps, failures: { tests: ["tests: case-a"] }, run: rewrite }
      : m.measure(base, reverts, steps, fresh),
  { commit: () => rewrite, reaches: () => true, range: () => ({ candidates: [rewrite], reverted: new Map() }) });
  assert.equal(result.kind, "held");
  assert.match(result.reason, /does not extend the first-parent/);
});

test("an initial newer main extends only the original run's matching identities", () => {
  const m = model(16, { 2: ["tests"] }), input = m.input(["tests"]);
  input.candidates = m.candidates.slice(0, 8);
  const result = search(input, m.measure, { commit: () => m.candidates.at(-1)!, reaches: () => true,
    range: () => ({ candidates: m.candidates, reverted: new Map() }) });
  assert.equal(result.kind === "culprit" && result.commit, m.candidates[2]);
  assert.deepEqual("range" in result && result.range, {tip: m.candidates[15], candidates: 16});
});

test("a repeated census CPU timeout extends the culprit range when its supervisor samples differ", t => {
  const step="test262-census-llvm",path="test/staging/sm/String/string-upper-lower-mapping.js";
  const identity=(detail:string)=>{
    const row=censusCpuTimeout("emit",detail);
    const transcript=censusReport([`${path}: pass -> no-verdict (timeout (${row.why}))`])+
      `\n  TIMEOUT DIAGNOSTIC: ${path}: ${row.timeoutDiagnostic}`;
    const filtered=recordedCensus(t,transcript);
    assert.ok(filtered.stdout.includes(row.timeoutDiagnostic));
    const failures=censusFailureIdentity(filtered.stdout);
    assert.ok(failures);
    return failures;
  };
  const original=identity("systemd-run used its 600 s CPU bound: process 789539 own CPU reached 614.930 s");
  const later=identity("systemd-run used its 600 s CPU bound: process 912347 own CPU reached 603.710 s");
  const m=model(16,{2:[step]}),input=m.input([step]);
  input.candidates=input.candidates.slice(0,8);
  input.failures={[step]:original};
  const tip=m.candidates.at(-1)!;
  const result=search(input,(...args)=>{
    const probe=m.measure(...args);
    return probe.verdict==="red"?{...probe,failures:{[step]:later}}:probe;
  },{commit:()=>tip,reaches:()=>true,range:()=>({candidates:m.candidates,reverted:new Map()})});
  assert.deepEqual(original,later);
  assert.equal(result.kind==="culprit"&&result.commit,m.candidates[2]);
  assert.deepEqual("range" in result&&result.range,{tip,candidates:16});
});

test("an initial newer main cannot turn an original flake into a later culprit", () => {
  const m = model(16, { 12: ["tests"] }), input = m.input(["tests"]);
  input.candidates = m.candidates.slice(0, 8); delete input.failures;
  const result = search(input, m.measure, {commit: () => m.candidates[15]!, reaches: () => true,
    range: () => { throw Error("an unknown identity cannot extend the range"); }});
  assert.equal(result.kind, "flaky");
  assert.ok(m.calls.some(p => p.base === 7 && p.fresh), "confirm the original tip, not the later defect's tip");
});

test("a known initial identity change confirms the original tip, preserves flakes and otherwise holds with both identities", () => {
  for (const originalRed of [false, true]) {
    const m = model(16, originalRed ? {2: ["tests"]} : {}), input = m.input(["tests"]);
    input.candidates = m.candidates.slice(0, 8);
    const result = search(input, (base, reverts, steps, fresh) => base === m.candidates[15]
      ? {base, reverts, steps, verdict: "red", failed: steps, failures: {tests: ["tests: case-y"]}, run: "newest-y"}
      : m.measure(base, reverts, steps, fresh),
    {commit: () => m.candidates[15]!, reaches: () => true, range: () => { throw Error("changed identity cannot extend"); }});
    assert.equal(result.kind, originalRed ? "held" : "flaky");
    assert.ok(m.calls.some(p => p.base === 7 && p.fresh));
    if (result.kind === "held") assert.match(result.reason, /old .*case-a.*current .*case-y/);
  }
});

test("missing original identity keeps an old-range finding and a named note when main stays put", () => {
  const m = model(20, {2: ["tests"]}), input = m.input(["tests"]);
  input.candidates = m.candidates.slice(0, 8); delete input.failures;
  const result = search(input, (...args) => {
    const p = m.measure(...args); delete p.failures;
    return p;
  }, {commit: () => m.candidates[15]!, reaches: () => true, range: () => { throw Error("no identity means no extension"); }});
  assert.equal(result.kind === "culprit" && result.commit, m.candidates[2]);
  assert.deepEqual("range" in result && result.range, {tip: m.candidates[7], candidates: 8});
  assert.equal("note" in result && result.note, "no failure identity for tests: range not extended");
});

for (const start of [7, 15]) {
  test(`a later tip with missing identity cannot invalidate the pinned search starting at c${start}`, () => {
    const m = model(20, {2: ["tests"]}), input = m.input(["tests"]);
    input.candidates = m.candidates.slice(0, 8); delete input.failures;
    let tip = m.candidates[start]!;
    const result = search(input, (...args) => {
      const p = m.measure(...args); delete p.failures;
      if (p.base === m.candidates[2] && args[3]) tip = m.candidates[19]!;
      return p;
    }, {commit: () => tip, reaches: () => true, range: () => { throw Error("no identity means no extension"); }});
    assert.equal(result.kind, "culprit");
    assert.equal(result.commit, m.candidates[2]);
    assert.deepEqual(result.range, {tip: m.candidates[7], candidates: 8});
    assert.equal(result.main?.through, m.candidates[start]);
    assert.equal(result.note, start === 7 ? undefined : "no failure identity for tests: range not extended");
    assert.ok(!m.calls.some(p => p.base === 19), "the later tip belongs to the next cycle");
  });
}

test("an initial narrowed failed-step set extends when its remaining identity is unchanged", () => {
  const m = model(16, {2: ["A"], 5: ["B"]}), input = m.input(["A", "B"]);
  input.candidates = m.candidates.slice(0, 8);
  const requests: {base: string; steps: string[]}[] = [];
  const result = search(input, (base, reverts, steps, fresh) => {
    requests.push({base, steps});
    if (base === m.candidates[15]) return {base, reverts, steps, verdict: "red", failed: ["B"], failures: {B: ["B: case-a"]}, run: "narrowed"};
    return m.measure(base, reverts, steps, fresh);
  }, {commit: () => m.candidates[15]!, reaches: () => true, range: () => ({candidates: m.candidates, reverted: new Map()})});
  assert.equal(result.kind === "culprit" && result.commit, m.candidates[5]);
  assert.deepEqual(result.kind === "culprit" && result.failed, ["B"]);
  assert.deepEqual("range" in result && result.range, {tip: m.candidates[15], candidates: 16});
  assert.ok(requests.slice(1).every(p => p.steps.join() === "B"));
});



test("a revert landing during proof only changes the next search's clean line", () => {
  const m = model(10, { 2: ["tests"], 6: ["tests"] });
  const input = { ...m.input(["tests"]), candidates: m.candidates.slice(0, 8) };
  let tip = input.candidates.at(-1)!;
  const measure: Measure = (base, reverts, steps, fresh) => {
    const index = m.candidates.indexOf(base);
    const p = m.measure(base, index >= 8 ? [...reverts, m.candidates[2]!] : reverts, steps, fresh);
    if (base === m.candidates[2] && fresh) tip = m.candidates[9]!;
    return p;
  };
  const main = { commit: () => tip, reaches: () => true, range: () => ({
    candidates: m.candidates, reverted: new Map([[m.candidates[2]!, m.candidates[8]!]]),
  }) };
  const first = search(input, measure, main);
  assert.equal(first.kind === "culprit" && first.commit, m.candidates[2]);
  const between = m.calls.length;
  assert.ok(m.calls.every(call => call.base < 8 && call.reverts.length === 0));
  const next = search(m.input(["tests"], [], [[2, 8]]), measure, main);
  assert.equal(next.kind === "culprit" && next.commit, m.candidates[6]);
  assert.ok(m.calls.slice(between).some(call => call.base >= 2 && call.base < 8 && call.reverts.includes(2)));
});

test("initial range extension uses identities carried by the real C census filter", t => {
  const step = "test262-cases", raw = censusReport(["test/split/separator-undef.js: pass -> no-verdict (crash)"]);
  const filtered = recordedCensus(t, raw); assert.equal(filtered.status, 1);
  const identity = censusFailureIdentity(filtered.stdout); assert.ok(identity, "C step output must retain its identity");
  const m = model(16, {2: [step]}), input = m.input([step]);
  input.candidates = m.candidates.slice(0, 8); input.failures = {[step]: identity};
  let extensions = 0;
  const result = search(input, (...args) => {
    const p = m.measure(...args);
    if (p.failed.length) p.failures = {[step]: identity};
    return p;
  }, {commit: () => m.candidates[15]!, reaches: () => true, range: () => {
    extensions++; return {candidates: m.candidates, reverted: new Map()};
  }});
  assert.equal(result.kind === "culprit" && result.commit, m.candidates[2]);
  assert.equal(extensions, 1, "the C record's preserved original identity authorizes the extension");
  assert.deepEqual("range" in result && result.range, {tip: m.candidates[15], candidates: 16});
});

for (const [step, path] of [
  ["format", "runtime/c/nts_runtime.c"],
  ["rustfmt", "compiler/core/src/lib.rs"],
  ["reformat", "tooling/gate/owed.mjs"],
] as const) {
  test(`${step} attributes the first red and compares its frame at the initial pin`, () => {
    const frame = failureIdentityFrame(step, [["path", path]]);
    assertFramedSearch(step, `first diagnostic\n${frame}`, `different noise and run path\n${frame}`,
      failureIdentityFrame(step, [["path", "other/file"]]), frame.slice(0, -1), [["path", path]]);
  });
}

function differentialCheck(answers: {compiled: string; node: string}[]): DecodedCheck {
  return decodeCheck("json-v1", answers.length ? 1 : 0, JSON.stringify({
    version: 1, status: answers.length ? "disagrees" : "agrees",
    counts: {functions: 1, expected: 2, compared: 2, unavailable: 0, runtime_declined: 0,
      timeouts: 0, approximated: 0, disagreements: answers.length, aborts: 0},
    oracle: {expected: 2, received: 2, complete: true}, refusals: [], disagreements: answers, aborts: [], error: null,
  }));
}

for (const step of ["rc", "llvm-rc", "examples", "llvm", "jvm"] as const) {
  test(`${step} attributes a precise differential regression across passing fixture changes`, () => {
    const backend = step === "llvm-rc" ? "llvm" : step === "llvm" || step === "jvm" ? step : "c";
    const answers = [{compiled: "f 0 4", node: "f 0 3"}, {compiled: "f 1 5", node: "f 1 3"}];
    const frame = (findings: typeof answers, passing: string): string => {
      const failing = differentialCheck(findings);
      if (backend === "c") return comparisonFailureFrame(step, backend, [{fixture: "tests/programs/subject", record: failing}])!;
      const rows: [string, DecodedCheck][] = [
        ["subject", failing], ["typed-array-aliasing", differentialCheck([{compiled: passing, node: "allowed"}])],
        [passing, differentialCheck([])],
      ];
      const result = backendExamples(rows, {backend, floor: 1, label: "control", limits: new Map(), sourceRoots: new Map()},
        () => {}, () => {});
      return failureIdentityFrame(step, result.failures!);
    };
    const original = frame(answers, "old-pass");
    const same = frame([...answers].reverse(), "new-pass");
    const changed = frame([answers[0]!, {compiled: "f 1 6", node: "f 1 3"}], "new-pass");
    assertFramedSearch(step, `first worker\n${original}`, `different run\n${same}`, changed,
      original.slice(0, -1), answers.map(({compiled, node}) =>
        ["disagrees", "tests/programs/subject", backend, JSON.stringify([compiled, node])]));
    assert.deepEqual(readFailureIdentities("fixture", [step], () => original + same), {});
  });
}

test("a new floor breach holds the search even when the earlier wrong answer persists", () => {
  const step = "llvm", m = model(7, {});
  const first = m.candidates[2]!, breach = m.candidates[5]!, pendingAdded = m.candidates[6]!;
  const agrees = differentialCheck([]), wrong = differentialCheck([{compiled: "f 0 3", node: "f 0 2"}]);
  const bare = decodeCheck("legacy", 0, "nothing to check");
  const pending = decodeCheck("json-v1", 0, '{"version":1,"status":"pending","counts":null,"oracle":null,"refusals":[],"disagreements":[],"aborts":[],"error":null}');
  const measure: Measure = (base, reverts, steps, fresh) => {
    const p = m.measure(base, reverts, steps, fresh);
    const index = m.candidates.indexOf(base);
    const disagrees = index >= 2 && !reverts.includes(first);
    const examples: [string, DecodedCheck][] = [
      ["a", index >= 5 ? bare : agrees], ["b", agrees], ["c", agrees], ["x", disagrees ? wrong : bare],
    ];
    if (base === pendingAdded) examples.push(["new", pending]);
    const result = backendExamples(examples, {backend: step, floor: 3, label: "control", limits: new Map(), sourceRoots: new Map()},
      () => {}, () => {});
    const log = result.failures ? failureIdentityFrame(step, result.failures) : "";
    return {...p, verdict: result.status ? "red" : "green", failed: result.status ? [step] : [],
      failures: readFailureIdentities("fixture", steps, () => log)};
  };
  const original = measure(first, [], [step], false);
  const input = {...m.input([step]), start: breach, candidates: m.candidates.slice(0, 3), failures: original.failures, targets: original.failures};
  const result = search(input, measure, {commit: () => breach, reaches: () => true});
  assert.equal(result.kind, "held");
  assert.match(result.reason, /could not be measured: no failure identity for llvm/);
  assert.deepEqual(result.probes.find(probe => probe.base === breach)?.failures, {});
  const reverted = measure(breach, [first], [step], true);
  assert.equal(reverted.verdict, "red");
  assert.deepEqual(reverted.failures, {});
  for (const base of [breach, pendingAdded]) {
    const probe = measure(base, [], [step], true);
    assert.equal(probe.verdict, "red");
    assert.deepEqual(aim(probe.failed, probe.failures, [{commit: first, steps: [step], failures: original.failures}], SUBJECT_IDENTITY_STEPS),
      {steps: [], targets: {}, awaiting: [{step, culprit: first}]});
    const aimed = aimedAt(probe, original.failures);
    assert.equal(aimed.verdict, "skip");
    assert.match(aimed.reason ?? "", /no failure identity for llvm/);
  }
});

test("example-refusals attributes a new refusal across changes to passing projects", t => {
  const step = "example-refusals", root = testScratch(t, step);
  const entry = fixtureInput(new URL("../gate/example-refusals-step.ts", import.meta.url), {
    dataNamespaces: {"tests/programs": "example refusal cases"},
  });
  for (const name of ["known", "subject", "invalid", "unsupported"]) {
    const project = join(root, "tests/programs", name);
    mkdirSync(project, {recursive: true});
    writeFileSync(join(project, "tsconfig.json"), "{}");
  }
  copyModuleClosure([entry], root);
  writeFileSync(join(root, "tooling/gate/example-refusals"), "# fixture limits\nknown 2 accepted refusals\n");
  const bin = join(root, "compiler");
  writeFileSync(bin, `#!/bin/sh
case "$1:$2" in
  hir:tests/programs/known/tsconfig.json)
    case "$KNOWN" in
      panic) printf "\nthread 'main' (15) panicked at /source/compile.rs:41:3:\ninvalid layout\n" >&2; exit 101 ;;
      killed) kill -KILL "$$" ;;
      rejected) exit 75 ;;
    esac
    count=${'$'}{KNOWN:-2} ;;
  hir:tests/programs/subject/tsconfig.json) count=${'$'}{SUBJECT:-0} ;;
  *) exit 2 ;;
esac
while [ "$count" -gt 0 ]; do
  printf '  -- /fixture/source.ts:12:1 NTS1001 a refusal\n'
  count=$((count - 1))
done
`, {mode: 0o755});
  const env = fixtureEnvironment(t, {NTS_BIN: bin});
  const run = (subject: number, known: string, status: number) => {
    const result = spawnTest(process.execPath, [join(root, "tooling/gate/example-refusals-step.ts"), "2"], {
      cwd: root, encoding: "utf8", env: {...env, SUBJECT: String(subject), KNOWN: known},
    });
    assert.equal(result.status, status, result.stdout + result.stderr);
    return result.stdout;
  };
  assert.doesNotMatch(run(0, "2", 0), /nts failure identity/);
  const red = run(1, "2", 1), same = run(1, "0", 1), changed = run(0, "3", 1);
  assert.match(same, /known refuses nothing now, was 2/);
  assert.match(changed, /known refuses 3, up from 2/);
  assert.deepEqual(readFailureIdentities("fixture", [step], () => changed), {
    [step]: ['["above-refusal-limit","known","2","3"]'],
  });
  assert.deepEqual(readFailureIdentities("fixture", [step], () => run(0, "panic", 1)), {
    [step]: [JSON.stringify(["compiler-panic", "known", "thread 'main' panicked: invalid layout"])],
  });
  const incomplete = run(1, "killed", 1);
  assert.match(incomplete, /known: nts hir NOT MEASURED/);
  assert.doesNotMatch(run(1, "rejected", 1), /nts failure identity/);
  assertFramedSearch(step, red, same, changed, incomplete, [["unlisted-refusal", "subject", "1"]]);
});

const profileBaseline = fileInput(new URL("../../results/profile/node-refusal-pairs.tsv", import.meta.url));

test("the profile record names its source and fits within its ceiling", () => {
  const baseline = readProfileBaseline(readFileSync(profileBaseline, "utf8"));
  assert.match(baseline.commit, /^[0-9a-f]{40}$/);
  assert.ok(baseline.ceiling >= baseline.pairs.length);
});

test("the other profile guards identify their observed failures", () => {
  const identity = (text: string) => readFailureIdentities("fixture", ["profile"], () => text).profile;
  assert.deepEqual(identity("  no runtime/node modules found -- this step checked nothing\n"), ['["no-runtime-modules"]']);
  assert.deepEqual(identity("  the emitter panicked on: z a\n"), ['["emitter-panic","a"]', '["emitter-panic","z"]']);
  const floor = "  2 modules emitted, 0 refusal(s)\nprofile definitions: b 3\nprofile definitions: a 2\n" +
    "  ^ 5 definitions, below the floor of 17500 -- code stopped being emitted\n";
  assert.deepEqual(identity(floor), ['["definition-floor",17500,[["a",2],["b",3]]]']);
  assert.equal(identity(floor.replace("profile definitions: a 2\n", "")), undefined);
  assert.deepEqual(identity("  expected invalid HIR in: a \n  actually invalid in:     CRASHED:b \n"),
    ['["missing-known-invalid-hir","a"]', '["unexpected-hir","CRASHED:b"]']);
});

function profileFixture(t: TestContext) {
  const tree = testScratch(t, "profile-identity");
  copyModuleClosure([
    fixtureInput(new URL("../gate/all.sh", import.meta.url), {dataNamespaces: {}}),
    fixtureInput(new URL("../gate/token.sh", import.meta.url), {dataNamespaces: {}}),
    fixtureInput(new URL("../census/node-refusals.ts", import.meta.url), {dataNamespaces: {}}),
  ], tree);
  const module = join(tree, "runtime/node/fixture");
  const baseline = join(tree, "results/profile/node-refusal-pairs.tsv");
  const observations = join(tree, "observations");
  mkdirSync(module, {recursive: true});
  mkdirSync(observations);
  writeFileSync(join(module, "tsconfig.json"), "{}\n");
  const diagnostics = join(observations, "fixture.sites");
  const emitter = join(tree, "emitter");
  writeFileSync(emitter, `#!/bin/sh
if [ "$1" = hir ]; then exit 0; fi
[ "$1" = emit-c ] && [ "$3" = --out ] || exit 2
mkdir -p "$4"
awk 'BEGIN { for (i = 0; i < 17500; i++) print "void generated() {" }' > "$4/program.c"
cat "$PROFILE_DIAGNOSTICS" >&2
exit "$PROFILE_EMITTER_STATUS"
`, {mode: 0o755});
  const environment = (status: number) => fixtureEnvironment(t, {
    NTS_BIN: emitter, PROFILE_DIAGNOSTICS: diagnostics, PROFILE_EMITTER_STATUS: String(status),
  });
  const run = (diagnosticsText: string, status = 0) => {
    writeFileSync(diagnostics, diagnosticsText + "\n");
    return spawnTest("sh", [join(tree, "tooling/gate/all.sh"), "--call", "profile"], {
      cwd: tree, env: environment(status), encoding: "utf8",
    });
  };
  const record = (ceiling: number) => spawnTest(process.execPath, [
    join(tree, "tooling/census/node-refusals.ts"), "--from", observations, "--record",
    "--ceiling", String(ceiling), "--commit", "a".repeat(40),
  ], {cwd: tree, env: environment(0), encoding: "utf8"});
  const row = (site: number, cause = "accepted") => `${module}/src.ts:${site}:1: NTS1001 ${cause}`;
  const accepted = [1, 2, 3, 4].map(site => row(site));
  writeFileSync(diagnostics, accepted.join("\n") + "\n");
  writeFileSync(join(observations, "fixture.status"), "0\n");
  const written = record(4);
  assert.equal(written.status, 0, written.stdout + written.stderr);
  const saved = readFileSync(baseline, "utf8");
  const refused = record(3);
  assert.equal(refused.status, 1, refused.stdout + refused.stderr);
  assert.match(refused.stderr, /ceiling at least as large as its pair count/);
  assert.equal(readFileSync(baseline, "utf8"), saved);
  return {accepted, row, run};
}

test("a profile red keeps its introduced pairs as accepted pairs churn before the search pin", t => {
  const f = profileFixture(t), step = "profile", steps = [step];
  const existing = f.row(5, "standing refusal"), introduced = f.row(6, "new refusal");
  const key = (site: number, cause: string) => JSON.stringify([`runtime/node/fixture/src.ts:${site}:1`, cause]);
  const standing = key(5, "standing refusal"), target = key(6, "new refusal");
  const red = (rows: string[]) => {
    const p = f.run(rows.join("\n"));
    assert.equal(p.status, 1, p.stdout + p.stderr);
    assert.match(p.stdout, /above the ceiling of 4/);
    return p.stdout;
  };
  const identity = (log: string) => readFailureIdentities("fixture", steps, () => log);
  const initial = red([...f.accepted.slice(0, 3), existing, introduced]);
  const historical = red([...f.accepted, existing, introduced]);
  const newest = red([introduced, ...f.accepted.slice(1).reverse(), existing, introduced, "unrelated diagnostic"]);
  const before = red([...f.accepted, existing]);
  const changed = red([...f.accepted.slice(1), existing, f.row(6, "a different refusal")]);
  const green = f.run(f.accepted.join("\n"));
  assert.equal(green.status, 0, green.stdout + green.stderr);
  assert.doesNotMatch(green.stdout, /^profile refusal ceiling: /m);
  const partial = f.run([...f.accepted, existing].join("\n"), 1);
  assert.equal(partial.status, 1, partial.stdout + partial.stderr);
  assert.match(partial.stdout, /above the ceiling of 4/);
  assert.deepEqual(identity(partial.stdout), {});
  assert.match(historical, /6 \(site, cause\) pair\(s\), above/);
  for (const log of [initial, historical, newest]) assert.deepEqual(identity(log), {profile: [standing, target]});
  assert.deepEqual(identity(changed), {profile: [standing, key(6, "a different refusal")]});

  const withoutDetail = (log: string) => log.replace(/^profile refusal ceiling: .*\n/m, "");
  const [receipt] = initial.match(/^profile refusal ceiling: .*/m)!;
  const reordered = initial.replace(receipt, receipt.replace(`[${standing},${target}]`, `[${target},${standing},${target}]`));
  assert.notEqual(initial, reordered);
  assert.deepEqual(identity(reordered), identity(initial));
  assert.deepEqual(identity(reordered + receipt + "\n"), identity(initial));
  assert.deepEqual(identity(initial.replace(/(^profile refusal ceiling: .*?)\}\n/m, "$1\n")), {});
  assert.deepEqual(identity(initial.replace(/"matched":3/, '"matched":2')), {});
  assert.deepEqual(identity(initial.replace("5 (site, cause) pair(s), above", "6 (site, cause) pair(s), above")), {});
  for (const mode of ["complete", "missing", "changed"] as const) {
    const m = model(10, {2: steps}), input = m.input(steps);
    input.candidates = m.candidates.slice(0, 8);
    input.failures = identity(mode === "missing" ? withoutDetail(initial) : initial);
    if (mode === "complete") input.targets = aim(steps, input.failures, [{commit: "standing", steps, failures: {profile: [standing]}}], SUBJECT_IDENTITY_STEPS).targets;
    const result = search(input, (...args) => {
      const p = m.measure(...args);
      const index = m.candidates.indexOf(p.base);
      if (p.failed.length || (mode === "complete" && index >= 0)) {
        const log = index < 2 ? before : index < 7 ? historical : index === 7 ? initial : mode === "changed" ? changed : newest;
        return {...p, verdict: "red", failed: steps,
          failures: identity(mode === "missing" ? withoutDetail(log) : log)};
      }
      return p;
    }, {commit: () => m.candidates[9]!, reaches: () => true, range: (_good, end) => ({
      candidates: m.candidates.slice(0, m.candidates.indexOf(end) + 1), reverted: new Map(),
    })});
    if (mode === "complete") {
      assert.equal(result.kind === "culprit" && result.commit, m.candidates[2]);
      assert.deepEqual(result.kind === "culprit" && result.failures, {profile: [target]});
      assert.deepEqual("range" in result && result.range, {tip: m.candidates[9], candidates: 10});
    } else if (mode === "missing") {
      assert.equal(result.kind, "culprit");
      assert.equal(result.commit, m.candidates[2]);
      assert.deepEqual(result.range, {tip: m.candidates[7], candidates: 8});
      assert.match(result.note ?? "", /no failure identity for profile/);
    } else {
      assert.equal(result.kind, "held");
      assert.match(result.reason, /newest main changed the failure identity for profile/);
    }
  }
});

test("a known initial identity change cannot be masked by another step's missing detail", () => {
  const reasons: string[] = [];
  for (const steps of [["A", "B"], ["B", "A"]]) {
    const m = model(16, {2: ["A"], 5: ["B"]}), input = m.input(steps);
    input.candidates = m.candidates.slice(0, 8); input.failures = {B: ["B: case-a"]};
    const result = search(input, (...args) => {
      const p = m.measure(...args);
      if (p.failed.includes("B")) p.failures = {B: [p.base === m.candidates[15] ? "B: case-y" : "B: case-a"]};
      else p.failures = {};
      return p;
    }, {commit: () => m.candidates[15]!, reaches: () => true, range: () => { throw Error("must not extend"); }});
    assert.equal(result.kind, "held");
    assert.match(result.kind === "held" ? result.reason : "", /identity for B: old .*case-a.*current .*case-y/);
    reasons.push(result.reason);
  }
  assert.equal(reasons[0], reasons[1], "step order does not change the verdict or explanation");
});

/**
 * The service's handling of a search over a fixture history, as service.ts
 * does it: steps a standing fix-forward culprit broke are aimed or awaited, a
 * line that cannot be built is blocked, a proved culprit's revert lands when
 * it applies on main and its issue is told once otherwise, and a culprit
 * whose issue a later commit names is fixed forward.
 */
function replay({ history, runs }: { history: History; runs: string[] }) {
  type Known = { commit: string; steps: string[]; revert: string | null; failures?: Record<string, string[]>; foundOn: string };
  let culprits: Known[] = [], good = GOOD;
  const log: string[] = [], landed: string[] = [], dropped: string[] = [], told = new Map<number, number>();
  const issues = (commit: string) => history.get(commit).issues ?? [];
  for (const tip of runs) {
    history.advanceTo(tip);
    const before = history.measured;
    // A culprit whose issue a commit landed since it was found names is fixed forward.
    culprits = culprits.filter(c => c.revert !== null || !history.firstParents(c.foundOn, tip).some(x => issues(x).some(n => issues(c.commit).includes(n))));
    const failures = history.failures(tip, [], STEPS), failed = STEPS.filter(step => failures[step]);
    if (!failed.length) { culprits = []; good = tip; log.push(`${tip}: green`); continue; }
    const aimed = aim(failed, failures, culprits.filter(c => c.revert === null), SUBJECT_IDENTITY_STEPS);
    if (!aimed.steps.length) { log.push(`${tip}: awaiting ${aimed.awaiting.map(a => `${a.culprit} on ${a.step}`).join(", ")}`); continue; }
    const candidates = history.firstParents(good, tip);
    const reverted = history.revertsIn(candidates);
    const pending = culprits.filter(c => c.revert && !reverted.has(c.commit)).map(c => c.commit);
    const result = searchAtMain({ good, candidates, steps: aimed.steps, failures, pending, reverted, targets: aimed.targets }, (base, reverts, steps) => {
      const blocked = history.compose(reverts, base);
      return blocked ? { base, reverts, steps, verdict: "blocked", failed: [], run: "", blockedBy: blocked } : history.measure(base, reverts, steps);
    }, {
      commit: () => history.tip(), reaches: () => true,
      range: (g, t) => { const c = history.firstParents(g, t); return { candidates: c, reverted: history.revertsIn(c) }; },
      reach: (_good, commits) => commits.map(commit => ({ reached: history.get(commit).reaches, catalogue: STEPS })),
    });
    let line = `${tip}: ${result.kind}`;
    if (result.kind === "culprit" && !culprits.some(c => c.commit === result.commit)) {
      const revert = history.compose([result.commit], history.tip()) === null ? history.landRevert(result.commit) : null;
      if (revert) landed.push(result.commit);
      else for (const n of issues(result.commit)) told.set(n, (told.get(n) ?? 0) + 1);
      culprits.push({ commit: result.commit, steps: result.failed, revert, foundOn: tip, ...(result.failures ? { failures: result.failures } : {}) });
      dropped.push(...result.dropped ?? []);
      line += ` ${result.commit} on ${result.failed.join(",")}${revert ? ", reverted" : ", fix forward"}${result.dropped ? ", dropped by reach" : ""}`;
    }
    if (result.kind === "held" || result.kind === "blocked") line += `: ${result.reason}`;
    log.push(`${line} (${history.measured - before} probes)`);
  }
  return { log, probes: history.measured, landed, dropped, told: Object.fromEntries(told) };
}

test("an 11-26/27 history: two real culprits, a revert that applies nowhere, and no innocent revert", () => {
  const fixture = elevenTwentySix(), r = replay(fixture);
  assert.deepEqual(r.log, [
    "C: culprit A on ts, fix forward (4 probes)",
    "D: awaiting A on ts",
    "E: culprit E on ir, reverted (5 probes)",
    "Fn: culprit Fn on ts, reverted (5 probes)",
    "Fx: green",
    "c11: green",
    "c12: green",
    "c13: green",
  ]);
  assert.deepEqual(r.landed, ["E", "Fn"], "only real culprits are reverted");
  assert.ok(r.landed.every(commit => fixture.history.get(commit).breaks), "no revert of an innocent commit, so none to withdraw");
  assert.deepEqual(r.told, { 872: 1 }, "A's issue is told once, to fix forward");
  // Today's algorithm over the same history (docs/records/culprit-replay-1146.md):
  // 39 probes, culprits A B C D E Fn, D's innocent revert landed, #872 told 3 times.
  assert.equal(r.probes, 14);
  assert.ok(r.probes < 39);
});

test("a culprit the owed rules miss is still found, and named as a selection defect", () => {
  const r = replay(undeclaredReader());
  assert.deepEqual(r.dropped, ["X"]);
  assert.deepEqual(r.landed, ["X"]);
  assert.match(r.log[0]!, /^u6: culprit X on ts, reverted, dropped by reach/);
  // Today's algorithm, which has no reach filter, finds X in 6 probes; the
  // filter's miss costs the full-range search of what it dropped.
  assert.equal(r.probes, 9);
});

test("a revert that does not apply blocks the line, and the search stops instead of measuring around it", () => {
  const m = model(10, { 2: ["tests"], 6: ["tests"] });
  const bases: string[] = [];
  // c2's revert is pending, and does not apply from c5 on.
  const result = search(m.input(["tests"], [2]), (base, reverts, steps, fresh) => {
    if (reverts.includes(m.candidates[2]!) && m.candidates.indexOf(base) >= 5) {
      return { base, reverts, steps, verdict: "blocked", failed: [], run: "", blockedBy: m.candidates[2]!, reason: `the revert of c2 does not apply to ${base.slice(0, 2)}` };
    }
    bases.push(base);
    return m.measure(base, reverts, steps, fresh);
  });
  assert.equal(result.kind, "blocked");
  if (result.kind !== "blocked") return;
  assert.equal(result.culprit, m.candidates[2]);
  assert.equal(result.at, m.candidates[9], "the tip's own line cannot be built");
  assert.match(result.reason, /cannot be built: the revert of c2 does not apply/);
  assert.deepEqual(bases, [m.candidates[9]], "only newest main as-is was measured");
  assert.ok(result.probes.every(p => p.verdict !== "blocked"), "a line never built is no probe");
});

test("a line blocked during bisection stops it there", () => {
  const m = model(12, { 2: ["tests"], 9: ["tests"] });
  const probed: number[] = [];
  const result = search(m.input(["tests"], [2]), (base, reverts, steps, fresh) => {
    const i = m.candidates.indexOf(base);
    if (reverts.length && i >= 5 && i <= 7) return { base, reverts, steps, verdict: "blocked", failed: [], run: "", blockedBy: m.candidates[2]! };
    probed.push(i);
    return m.measure(base, reverts, steps, fresh);
  });
  assert.equal(result.kind, "blocked");
  assert.ok(!probed.some(i => i >= 5 && i <= 7));
  assert.ok(probed.length <= 2, `no probe around the blocked commit: ${probed}`);
});

test("only commits whose change reaches a red step are bisected; a culprit that reaches none is on no line", () => {
  const m = model(16, { 3: ["other"], 11: ["tests"] });
  const reaching = new Set([3, 5, 11, 15].map(i => m.candidates[i]!));
  let asked = 0;
  const result = search(m.input(["tests"], [3]), m.measure, {
    commit: () => m.candidates[15]!, reaches: () => true,
    reach: (_good, commits) => { asked++; return commits.map(commit => ({ reached: reaching.has(commit) && commit !== m.candidates[3] ? ["tests"] : ["other-step"], catalogue: ["tests", "other", "other-step"] })); },
  });
  assert.equal(asked, 1, "the range is asked once, whatever step sets the search filters it by");
  assert.equal(result.kind === "culprit" && result.commit, m.candidates[11]);
  assert.ok(m.calls.every(call => call.reverts.length === 0), "c3 reaches no red step, so its pending revert is not applied");
  const probed = new Set(m.calls.filter(call => !call.fresh).map(call => call.base));
  assert.ok([...probed].every(i => [5, 11, 15].includes(i)), `bisection probes only reaching commits: ${[...probed]}`);
  assert.deepEqual(m.calls.filter(call => call.fresh).map(call => call.base), [15, 11, 10], "the tip, then the proof: the culprit and its own first parent");
});

test("when reach is unknown every commit is kept", () => {
  const m = model(8, { 4: ["tests"] });
  let asked = 0;
  const result = search(m.input(["tests"]), m.measure, {
    commit: () => m.candidates[7]!, reaches: () => true,
    reach: () => { asked++; throw Error("selector unavailable"); },
  });
  assert.equal(result.kind === "culprit" && result.commit, m.candidates[4]);
  assert.equal(result.kind === "culprit" && result.dropped, undefined, "a kept commit is no selection defect");
  assert.equal(asked, 1, "the range is asked once, and its unknown answer kept");
});

test("a parent that cannot be measured holds the proof", () => {
  const m = model(8, { 4: ["tests"] });
  const result = search(m.input(["tests"]), (base, reverts, steps, fresh) => base === m.candidates[3] && fresh
    ? { base, reverts, steps, verdict: "skip", failed: [], run: "parent", reason: "tests: HELD" } : m.measure(base, reverts, steps, fresh));
  assert.equal(result.kind, "held");
  assert.match(result.kind === "held" ? result.reason : "", /the parent of c4.*could not be measured: tests: HELD/);
});

test("a step a standing fix-forward culprit broke is awaited, unless its failures go beyond that culprit's", () => {
  const standing = [{ commit: "A", steps: ["ts"], failures: { ts: ["ts: a"] } }];
  assert.deepEqual(aim(["ts", "ir"], { ts: ["ts: a"], ir: ["ir: e"] }, standing, SUBJECT_IDENTITY_STEPS),
    { steps: ["ir"], targets: {}, awaiting: [{ step: "ts", culprit: "A" }] });
  assert.deepEqual(aim(["ts"], { ts: ["ts: a", "ts: f"] }, standing, SUBJECT_IDENTITY_STEPS), { steps: ["ts"], targets: { ts: ["ts: f"] }, awaiting: [] });
  assert.deepEqual(aim(["ts"], {}, standing, SUBJECT_IDENTITY_STEPS).awaiting, [{ step: "ts", culprit: "A" }], "an unknown identity waits");
  assert.deepEqual(aim(["ts"], { ts: ["ts: f"] }, [{ commit: "A", steps: ["ts"] }], SUBJECT_IDENTITY_STEPS).awaiting, [{ step: "ts", culprit: "A" }],
    "a culprit with no recorded identity owns its whole step");
});

test("an aimed search sees only its targets: other failures of the step are green, and an unknown identity is unmeasured", () => {
  const m = model(10, { 2: ["ts"], 6: ["ts"] });
  const cases: Record<number, string> = { 2: "ts: a", 6: "ts: f" };
  const input = { ...m.input(["ts"]), failures: { ts: ["ts: a", "ts: f"] }, targets: { ts: ["ts: f"] } };
  const result = search(input, (base, reverts, steps, fresh): Probe => {
    const p = m.measure(base, reverts, steps, fresh), i = m.candidates.indexOf(base);
    return { ...p, failures: p.failed.length ? { ts: Object.entries(cases).filter(([at]) => Number(at) <= i).map(([, row]) => row) } : {} };
  });
  assert.equal(result.kind === "culprit" && result.commit, m.candidates[6], "c2's own failure does not count");
  assert.deepEqual(result.kind === "culprit" && result.failures, { ts: ["ts: f"] }, "the culprit's identity is what it was aimed at");
  const unknown = search(input, (base, reverts, steps, fresh) => { const p = m.measure(base, reverts, steps, fresh); delete p.failures; return p; });
  assert.equal(unknown.kind, "held", "nothing can be judged without the identity");
});

test("a tooling red is bisected only over commits whose owed test files meet the red files, or that owe the whole suite", () => {
  const m = model(12, { 7: ["tooling"] });
  const owed: Record<number, string[] | null> = { 0: ["tooling/b.test.ts"], 1: ["tooling/b.test.ts"], 2: ["tooling/b.test.ts"], 4: null,
    5: ["tooling/c.test.ts"], 6: ["tooling/b.test.ts"], 7: ["tooling/a.test.ts", "tooling/c.test.ts"], 8: ["tooling/c.test.ts"], 9: ["tooling/c.test.ts"] };
  const input = { ...m.input(["tooling"]), failures: { tooling: ["tooling/a.test.ts"] } };
  const result = search(input, m.measure, {
    commit: () => m.candidates[11]!, reaches: () => true,
    reach: (_good, commits) => commits.map((_, i) => i in owed
      ? { reached: ["tooling"], catalogue: ["tests", "tooling"], tooling: owed[i] } : { reached: ["tests"], catalogue: ["tests", "tooling"] }),
  });
  assert.equal(result.kind === "culprit" && result.commit, m.candidates[7]);
  assert.equal(result.kind === "culprit" && result.dropped, undefined);
  const probed = new Set(m.calls.filter(call => !call.fresh).map(call => call.base));
  assert.ok([...probed].every(i => [4, 7].includes(i)), `only c4 (the whole suite) and c7 (meets a.test.ts) are bisected: ${[...probed]}`);
  assert.ok(![0, 1, 2, 5, 6, 8, 9].some(i => probed.has(i)), "a commit owing only other test files is not probed");
});

test("a tooling reach counts only where its owed files meet the red files, or it owes the whole suite", () => {
  const narrow = { reached: ["tooling"], catalogue: ["tooling"], tooling: ["tooling/a.test.ts"] };
  assert.equal(reachesAny(narrow, ["tooling"], ["tooling/a.test.ts", "tooling/z.test.ts"]), true);
  assert.equal(reachesAny(narrow, ["tooling"], ["tooling/z.test.ts"]), false);
  assert.equal(reachesAny(narrow, ["tooling"]), true, "no red file known: the step");
  assert.equal(reachesAny({ ...narrow, tooling: null }, ["tooling"], ["tooling/z.test.ts"]), true, "the whole suite");
  assert.equal(reachesAny({ reached: ["tooling"], catalogue: ["tooling"] }, ["tooling"], ["tooling/z.test.ts"]), true, "no scope: the whole suite");
  assert.equal(reachesAny({ ...narrow, reached: ["tests", "tooling"], catalogue: ["tests", "tooling"] }, ["tests", "tooling"], ["tooling/z.test.ts"]), true,
    "the files narrow only the tooling step");
});

test("a reach touches a step it reaches, a step its rules do not know, and everything when unknown", () => {
  const reach = { reached: ["tests"], catalogue: ["tests", "tooling"] };
  assert.equal(reachesAny(reach, ["tests"]), true);
  assert.equal(reachesAny(reach, ["tooling"]), false);
  assert.equal(reachesAny(reach, ["new-step"]), true, "a step the commit's rules do not know");
  assert.equal(reachesAny(null, ["tooling"]), true, "unknown reach keeps the commit");
});

test("an interop search bisects on the projects that fail at the red tip, not on any red in the step (#1413)", () => {
  const result = twoInteropFailures(interopFailureIdentity, SUBJECT_IDENTITY_STEPS);
  assert.equal(result.kind, "culprit");
  assert.equal(result.kind === "culprit" && result.commit, "T", "T introduced the tip's java-from-ts");
  assert.deepEqual(result.kind === "culprit" && result.failures, { interop: [JSON.stringify(["failed", "java-from-ts"])] });
  assert.deepEqual(result.range, { tip: "c11", candidates: 12 }, "the same identity at newest main extends the range");
  const p = result.probes.find(probe => probe.base === "c5");
  assert.ok(p, "the search measured c5, where only P's ts-from-java fails");
  assert.equal(p.verdict, "green", "a failure of another project is not the tip's red");
});

test("a rust-inputs search aims at its red subjects and extends through a matching newer red", () => {
  const step="rust-inputs";
  const candidates=["first-red","old-red","culprit","tip"];
  const newest="newest";
  const histories=[
    {old:["target","src/older.rs"],current:["target","src/lib.rs"]},
    {old:["test","src/lib.rs","case::older"],current:["test","src/lib.rs","case::current"]},
  ] as const;
  for(const {old,current} of histories){
    const failuresAt=(base:string)=>{
      const row=base==="first-red"||base==="old-red"?old:base===GOOD?undefined:current;
      return readFailureIdentities("fixture",[step],()=>row?failureIdentityFrame(step,[row]):"");
    };
    const failures=failuresAt("tip");
    const aimed=aim([step],failures,[],SUBJECT_IDENTITY_STEPS);
    assert.deepEqual(aimed.targets,{[step]:[JSON.stringify(current)]});
    const result=search({good:GOOD,candidates,steps:aimed.steps,targets:aimed.targets,failures,pending:[],reverted:new Map()},
      (base,reverts,steps)=>{
        const red=base!==GOOD;
        return {base,reverts,steps,run:base,verdict:red?"red":"green",failed:red?steps:[],failures:failuresAt(base)};
      },{commit:()=>newest,reaches:()=>true});
    assert.equal(result.kind,"culprit");
    assert.equal(result.commit,"culprit");
    assert.deepEqual(result.failures,failures);
    assert.equal(result.probes.find(probe=>probe.base==="old-red")?.verdict,"green");
    assert.deepEqual(result.range,{tip:newest,candidates:5});
  }
});

test("a rust-inputs replay can prove a harness while its coverage path remains unmeasured", () => {
  const step="rust-inputs", harness=["target","src/lib.rs"] as const, path=["path","runtime/data"] as const;
  const harnessRow=JSON.stringify(harness), pathRow=JSON.stringify(path);
  const partial=failureIdentityFrame(step,[harness],["path"]);
  const full=failureIdentityFrame(step,[harness,path]);
  const steps=[step], candidates=["older-green","culprit","tip"], latest="newest";
  function observation(base:string, reverts:string[], requested:string[], log:string):Probe {
    const read=()=>log;
    return {base,reverts,steps:requested,run:base,verdict:log?"red":"green",failed:log?requested:[],
      failures:readFailureIdentities("fixture",requested,read),unmeasuredSubjects:readUnmeasuredSubjects("fixture",requested,read)};
  }
  const historical=observation("culprit",[],steps,partial);
  const pathTargets={[step]:[pathRow]};
  assert.equal(aimedAt(historical,pathTargets).verdict,"skip");
  assert.match(aimedAt(historical,pathTargets).reason??"",/did not measure \["path","runtime\/data"\]/);
  assert.equal(aimedAt(observation("culprit",[],steps,failureIdentityFrame(step,[harness])),pathTargets).verdict,"green");
  const main={commit:()=>latest,reaches:()=>true};
  const failures=readFailureIdentities("fixture",steps,()=>full);
  const targets=aim(steps,failures,[],SUBJECT_IDENTITY_STEPS).targets;
  const input={good:GOOD,candidates,steps,targets,failures,pending:[],reverted:new Map<string,string>()};
  const measure=(newestLog:string):Measure=>(base,reverts,requested)=>observation(base,reverts,requested,
    base==="culprit"?partial:base==="tip"?full:base===latest?newestLog:"");
  const extended=search(input,measure(full),main);
  assert.equal(extended.kind,"culprit");
  assert.equal(extended.commit,"culprit");
  assert.deepEqual(extended.range,{tip:latest,candidates:4});
  assert.deepEqual(extended.failures,{[step]:[harnessRow]});
  assert.match(extended.note??"",/culprit: rust-inputs did not measure \["path","runtime\/data"\]/);

  const incompleteNewest=search(input,measure(partial),main);
  assert.equal(incompleteNewest.kind,"culprit");
  assert.deepEqual(incompleteNewest.range,{tip:"tip",candidates:3});
  assert.match(incompleteNewest.note??"",/did not measure rust-inputs subjects \["path","runtime\/data"\]: range not extended/);

  const replayFailures=historical.failures!;
  const replayOnly=search({...input,failures:replayFailures,targets:replayFailures},measure(partial),main);
  assert.equal(replayOnly.kind,"culprit");
  assert.deepEqual(replayOnly.range,{tip:latest,candidates:4});
  assert.match(replayOnly.proof.red.reason??"",/did not measure coverage paths/);
});

test("counterfactual: main's interop reader, or an identity the search is not aimed at, names P, whose failure the tip does not have", () => {
  // Before #1413 interop fell through to the census reader, which finds no identity in its log.
  const before = twoInteropFailures(censusFailureIdentity, SUBJECT_IDENTITY_STEPS);
  assert.equal(before.kind === "culprit" && before.commit, "P");
  assert.match(before.kind === "culprit" ? before.note ?? "" : "", /no failure identity for interop: range not extended/);
  const unaimed = twoInteropFailures(interopFailureIdentity, new Set());
  assert.equal(unaimed.kind === "culprit" && unaimed.commit, "P", "an identity alone extends the range but still bisects on the verdict");
  assert.deepEqual(aim(["interop"], {}, [], SUBJECT_IDENTITY_STEPS), { steps: ["interop"], targets: {}, awaiting: [] },
    "a tip red with no readable identity keeps the verdict bisection");
});

test("an aimed interop probe whose identity cannot be read is never green: it is skipped with its reason", () => {
  const unreadable: Record<string, (log: string) => string> = {
    "truncated": log => log.slice(0, log.indexOf("interop project(s) FAILED") - 4),
    "a no-verdict row": log => log.replace(/^  (\S+) +FAILED$/m, "  $1 FAILED: its lane ended without a verdict for it"),
    "a crash before the summary": () => "thread 'main' panicked\n",
  };
  for (const [what, breakLog] of Object.entries(unreadable)) {
    const result = twoInteropFailures(interopFailureIdentity, SUBJECT_IDENTITY_STEPS, (base, log) => base === "c8" ? breakLog(log) : log);
    const p = result.probes.find(probe => probe.base === "c8");
    assert.ok(p, what);
    assert.equal(p.verdict, "skip", what);
    assert.match(p.reason ?? "", /no failure identity for interop/, what);
    assert.notEqual(result.kind === "culprit" && result.commit, "Q", `${what}: an unknown never makes its neighbour a culprit`);
    assert.ok(result.kind === "culprit" ? result.commit === "T" : result.kind === "ambiguous", what);
  }
});

test("a standing culprit is judged again on the subjects of its own red probe", () => {
  const row = (project: string) => JSON.stringify(["failed", project]);
  const standing = { commit: "6e80", steps: ["interop"] };
  assert.deepEqual(rejudge(standing, { interop: [row("java-from-ts")] }, { interop: [row("ts-from-java")] }, SUBJECT_IDENTITY_STEPS),
    { steps: [], failures: {}, dropped: ["interop"] }, "disjoint subjects: no culprit of that red");
  assert.deepEqual(rejudge(standing, { interop: [row("a"), row("b")] }, { interop: [row("b"), row("c")] }, SUBJECT_IDENTITY_STEPS),
    { steps: ["interop"], failures: { interop: [row("b")] }, dropped: [] }, "shared subjects complete the record");
  assert.equal(rejudge(standing, {}, { interop: [row("b")] }, SUBJECT_IDENTITY_STEPS), undefined, "an unknown red identity changes nothing");
  assert.equal(rejudge(standing, { interop: [row("b")] }, {}, SUBJECT_IDENTITY_STEPS), undefined, "an unknown proof changes nothing");
  assert.equal(rejudge({ ...standing, failures: { interop: [row("x")] } }, { interop: [row("b")] }, { interop: [row("c")] }, SUBJECT_IDENTITY_STEPS),
    undefined, "a recorded identity is never judged again");
  assert.equal(rejudge({ commit: "c", steps: ["ts"] }, { ts: ["a"] }, { ts: ["b"] }, SUBJECT_IDENTITY_STEPS), undefined,
    "a step with detailed rows was proved by its verdict");
  assert.equal(rejudge({ commit: "c", steps: ["tooling"] }, { tooling: ["a"] }, { tooling: ["b"] }, SUBJECT_IDENTITY_STEPS), undefined,
    "tooling files may be renamed across the range");
});

test("a skipped target project never proves a probe green, red elsewhere or passing (the retained fd85/6e80 shape)", () => {
  // The tip as wide-fd85afd3229b-20261203T200715Z: winui-hello FAILED. Its parent
  // as wide-probe-6e80ebef5c63-20261205T155918Z: ts-from-java FAILED, winui-hello
  // skipped for an unreachable Windows. A passing parent that skipped it is the same.
  const tip = interopLog({ "winui-hello": "failed", "ts-from-java": "ok", "macos-hello": "skipped" });
  const parents = {
    "red elsewhere": interopLog({ "winui-hello": "skipped", "ts-from-java": "failed", "macos-hello": "skipped" }),
    "passing": interopLog({ "winui-hello": "skipped", "ts-from-java": "ok", "macos-hello": "skipped" }),
    "measured (control)": interopLog({ "winui-hello": "ok", "ts-from-java": "failed", "macos-hello": "skipped" }),
  };
  const probeOf = (base: string, log: string): Probe => {
    const read = (file: string) => file === join("run", "interop.log") ? log : null;
    const failures = readFailureIdentities("run", ["interop"], read), unrun = readUnmeasuredSubjects("run", ["interop"], read);
    const failed = failures.interop || /interop project\(s\) FAILED/.test(log) ? ["interop"] : [];
    return { base, reverts: [], steps: ["interop"], verdict: failed.length ? "red" : "green", failed, run: `run-${base}`,
      ...(failures.interop ? { failures } : {}), ...(unrun.interop ? { unmeasuredSubjects: unrun } : {}) };
  };
  const red = probeOf("child", tip);
  const aimed = aim(red.failed, red.failures, [], SUBJECT_IDENTITY_STEPS);
  assert.deepEqual(aimed.targets, { interop: [JSON.stringify(["failed", "winui-hello"])] });
  for (const [mode, parent] of Object.entries(parents)) {
    const result = searchAtMain({ good: GOOD, candidates: ["parent", "child"], steps: aimed.steps, failures: red.failures!, pending: [], reverted: new Map(), targets: aimed.targets },
      base => probeOf(base, base === "parent" ? parent : tip),
      { commit: () => "child", reaches: () => true, reach: (_good, commits) => commits.map(() => null), range: () => { throw Error("no newer main"); } });
    const judged = result.probes.find(p => p.base === "parent");
    if (mode === "measured (control)") {
      assert.equal(judged?.verdict, "green", mode);
      assert.equal(result.kind === "culprit" && result.commit, "child", "a parent that ran the target and passed it proves the child");
      continue;
    }
    assert.equal(judged?.verdict, "skip", mode);
    assert.match(judged?.reason ?? "", /interop did not measure \["failed","winui-hello"\], which the search is aimed at/, mode);
    assert.notEqual(result.kind, "culprit", `${mode}: a parent that never ran the target proves nothing`);
  }
});
