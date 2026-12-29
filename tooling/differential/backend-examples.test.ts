import assert from "node:assert/strict";
import test from "node:test";
import {backendExamples} from "./backend-examples.ts";
import {runBatch} from "./check-consumers.ts";
import {consumerExit, decodeCheck, Outcome} from "./check-report.ts";
import {COUNT_NAMES, type CheckRefusal, type DecodedCheck} from "./check-report-types.ts";
import {programDisagreements, type ScopedDisagreement} from "../gate/verdict-policy.ts";
import {framedFailureIdentity} from "../gate/failure-identity.ts";

const agrees = decodeCheck("legacy", 0, "checked 29 cases across 1 function(s)\nagreed on every case");
const run = (rows: [string, DecodedCheck][]) => {
  const stdout: string[] = [], stderr: string[] = [];
  const result = backendExamples([["control", agrees], ...rows], {backend: "jvm", floor: 1, label: "control",
    limits: new Map(), sourceRoots: new Map()},
    line => stdout.push(line), line => stderr.push(line));
  return {...result, stdout: stdout.join("\n"), stderr: stderr.join("\n")};
};

/** A compile the check stopped at its CPU bound: a recorded `timeout` outcome, which no scoped allowance names. */
const timedOut: DecodedCheck = {...agrees, outcome: Outcome.TIMEOUT, timeout: {stage: "compile", reason: "compile past its CPU bound"}};

/** A whole program the backend declined, function by function, as `nts check` reports it. */
const declined = (refusals: CheckRefusal[]): DecodedCheck => ({
  ...agrees, outcome: Outcome.BACKEND_DECLINED, checked: 0, refusals,
  report: {version: 4, status: "error", counts: null, oracle: null, refusals, disagreements: [], aborts: [],
    error: {kind: "backend_declined", source: null, message: `the backend declined ${refusals.length} function(s)`}},
});

test("registered source refusals account for pending and recorded partials on LLVM and JVM", () => {
  const name = "a-member-read-through-a-bracket";
  const root = {code: "NTS1001", message: "a member decided at run time"};
  const cascade = {stage: "lowering", code: "NTS1003", message: "calls the member that refused"} as const;
  const refusals = [{...root, stage: "lowering"} as const, cascade];
  const limits = new Map([[name, 1]]), sourceRoots = new Map([[name, [root]]]);
  const population = {functions: 2, expected: 58, unavailable: 29, runtime_declined: 0, timeouts: 0};
  for (const [backend, label] of [["llvm", "LLVM"], ["llvm", "LLVM-RC"], ["jvm", "JVM"]] as const) {
    const classify = (observed: CheckRefusal[], pending: boolean, runtime_declined = 0, limit = 1) => {
      const report = {version: 5, refusals: observed, disagreements: [], aborts: [], incomplete: [], error: null};
      const record = decodeCheck("json-v1", 0, JSON.stringify(pending
        ? {...report, status: "pending", counts: null, oracle: null, compiled: {...population, runtime_declined}}
        : {...report, status: "partial", compiled: null, counts: {...population, compared: 29 - runtime_declined, runtime_declined,
          programs: 0, approximated: 0, disagreements: 0, aborts: 0}, oracle: {expected: 58, received: 58, complete: true}}));
      const stdout: string[] = [], stderr: string[] = [];
      const result = backendExamples([["control", agrees], [name, record]], {backend, label, floor: 1,
        limits: limit === 1 ? limits : new Map([[name, limit]]), sourceRoots},
      line => stdout.push(line), line => stderr.push(line));
      return {...result, stdout: stdout.join("\n"), stderr: stderr.join("\n")};
    };
    for (const pending of [true, false]) {
      const accepted = classify(refusals, pending);
      assert.equal(accepted.status, 0, accepted.stderr);
      assert.match(accepted.stdout, /1 prepared refusal roots match/);
      assert.match(accepted.stdout, pending ? /1 of 1 examples agree/ : /2 of 2 examples agree/);
      assert.match(classify(refusals, pending, 0, 2).stdout, /lower the count/);
      const excess = classify([...refusals, {...root, stage: "lowering"}], pending);
      assert.equal(excess.status, 1);
      assert.deepEqual(excess.failures?.[0]?.slice(0, 4), ["partial-coverage", `tests/programs/${name}`, backend, "refusal-roots"]);
      // The backend's own diagnostic cannot replace the registered source root.
      const replacement = classify([{stage: "backend", code: "NTS4001", message: "another refusal"}], pending);
      assert.equal(replacement.status, 1);
      assert.match(replacement.stderr, /1 prepared refusal roots, registered limit 1, 0 match the source/);
      const withExtra = classify([...refusals, {stage: "backend", code: "NTS4001", message: "another refusal"}], pending, 0, 2);
      assert.equal(withExtra.status, 1);
      assert.match(withExtra.stderr, /2 prepared refusal roots, registered limit 2, 1 match the source/);
      const runtime = classify(refusals, pending, 1);
      assert.equal(runtime.status, 1);
      assert.deepEqual(runtime.failures, [["partial-coverage", `tests/programs/${name}`, backend, "runtime_declined", "1"]]);
    }
  }
});

/** The refusals a scoped allowance names, as the check that made them reported them. */
const observed = (entry: ScopedDisagreement): CheckRefusal[] => entry.failures.map(([, detail]) => {
  const [stage, code, message] = JSON.parse(detail!) as [CheckRefusal["stage"], string, string];
  return {stage, code, message};
});

const scoped = Object.entries(programDisagreements("jvm"))
  .filter((entry): entry is [string, ScopedDisagreement] => typeof entry[1] !== "string");

test("a scoped JVM allowance accepts exactly its observed failures, and fewer of them", () => {
  assert.deepEqual(scoped.map(([name]) => name).sort(), [
    "a-regexp-backreference-under-i",
    "a-regexp-backreference-under-i-control",
    "a-regexp-stored-in-erased-storage",
    "c-refusal-prunes-regexp-control",
    "regexp-case-folding",
    "regexp-literal-test",
    "regexp-sticky-retry",
    "regexp-unicode-property-escapes",
  ]);
  for (const [name, entry] of scoped) {
    const refusals = observed(entry);
    const accepted = run([[name, declined(refusals)]]);
    assert.equal(accepted.status, 0, accepted.stderr);
    assert.match(accepted.stdout, new RegExp(`allowed not to agree, and named here: ${name}`));
    const fewer = run([[name, declined(refusals.slice(1))]]);
    assert.equal(fewer.status, 0, fewer.stderr);
  }
});

test("a scoped JVM allowance keeps a timeout, invalid HIR or another refusal red", () => {
  for (const [name, entry] of scoped) {
    const refusals = observed(entry);
    const invalid: DecodedCheck = {...agrees, outcome: Outcome.INVALID_HIR, report: {version: 4, status: "error", counts: null,
      oracle: null, refusals: [], disagreements: [], aborts: [], error: {kind: "preparation", source: null, message: "invalid HIR"}}};
    // The literal path's refusal before its matcher was named (#1474's review).
    const unnamed = declined([...refusals.slice(1),
      {stage: "backend", code: "NTS4001", message: "a value of unrepresentable type: a native pointer to void (in `subject`)"}]);
    for (const record of [timedOut, invalid, unnamed]) {
      const refused = run([[name, record]]);
      assert.equal(refused.status, 1, `${name} ${record.outcome} passed:\n${refused.stdout}`);
      assert.match(refused.stderr, new RegExp(`not allowed by name: ${name}`));
      assert.match(refused.stdout, new RegExp(`${name} fails outside the failures its allowance names`));
    }
  }
});

test("a name-only allowance still accepts any completed failure", () => {
  const accepted = run([["typed-array-aliasing", timedOut]]);
  assert.equal(accepted.status, 0, accepted.stderr);
});

/** A completed wrong answer, decoded from `nts check`'s report: `subject()` as a mislowered matcher would answer it. */
const wrongAnswer = decodeCheck("json-v1", 1, JSON.stringify({version: 4, status: "disagrees",
  counts: {...Object.fromEntries(COUNT_NAMES.map(count => [count, 0])), programs: 0, functions: 1, expected: 1, compared: 1, disagreements: 1},
  oracle: {expected: 1, received: 1, complete: true}, refusals: [],
  disagreements: [{compiled: "falsefalsefalsefalsefalse", node: "truetruefalsefalsefalse"}], aborts: [], incomplete: [], error: null}));

/** `NTS_BACKEND=jvm gate.sh <fixture>`'s consumer over one fixture's completed check. */
async function programsBatch(name: string, record: DecodedCheck) {
  let stdout = "", stderr = "";
  const status = await runBatch("programs", name, false, {
    env: {NTS_BACKEND: "jvm", NTS_BIN: "/virtual/nts"},
    entries: () => [{name, project: `/virtual/${name}/tsconfig.json`, fixture: `tests/programs/${name}`, consumer: "program"}],
    read: () => undefined, exists: () => false, width: () => 1,
    observe: async () => ({record, exitCode: consumerExit(record, "program")}),
    createScratch: () => "/virtual/scratch", removeScratch: () => {},
    log: line => { stdout += line + "\n"; }, error: line => { stderr += line + "\n"; },
  });
  return {status, stdout, stderr};
}

test("the examples step and gate.sh read a scoped allowance alike: its declines pass, a wrong answer or a timeout fails", async () => {
  assert.equal(wrongAnswer.outcome, Outcome.DISAGREES);
  for (const [name, entry] of scoped) {
    const declines = declined(observed(entry));
    assert.equal(run([[name, declines]]).status, 0);
    const accepted = await programsBatch(name, declines);
    assert.equal(accepted.status, 0, accepted.stdout + accepted.stderr);
    assert.match(accepted.stdout, new RegExp(`allowed disagreement ${name}: `));
    for (const record of [wrongAnswer, timedOut]) {
      assert.equal(run([[name, record]]).status, 1, `${name} ${record.outcome} passed the examples step`);
      const refused = await programsBatch(name, record);
      assert.equal(refused.status, 1, `${name} ${record.outcome} passed gate.sh:\n${refused.stdout}`);
      assert.doesNotMatch(refused.stdout, /allowed disagreement/);
    }
  }
  // A name-only entry keeps gate.sh's reading: a completed wrong answer, and not a timeout.
  assert.equal((await programsBatch("typed-array-aliasing", wrongAnswer)).status, 0);
  assert.equal((await programsBatch("typed-array-aliasing", timedOut)).status, 1);
});

/** The C examples or rc step's consumer over fixtures' completed checks. */
async function cBatch(mode: "programs" | "rc", rows: [string, DecodedCheck][]) {
  let stdout = "", stderr = "";
  const records = new Map(rows);
  const status = await runBatch(mode, undefined, false, {
    env: {NTS_BACKEND: "c", NTS_BIN: "/virtual/nts", NTS_GATE_STEP: mode === "programs" ? "examples" : "rc"},
    entries: () => rows.map(([name]) => ({name, project: `/virtual/${name}/tsconfig.json`, fixture: `tests/programs/${name}`, consumer: "program" as const})),
    read: () => undefined, exists: () => false, width: () => 1,
    observe: async (_binary, entry) => { const record = records.get(entry.name)!; return {record, exitCode: consumerExit(record, "program")}; },
    createScratch: () => "/virtual/scratch", removeScratch: () => {},
    log: line => { stdout += line + "\n"; }, error: line => { stderr += line + "\n"; },
  });
  return {status, stdout, stderr};
}

/** A pending fixture's v5 report: every case answered, then the program aborted. */
const pendingAbort = (timeouts: number) => decodeCheck("json-v1", 0, JSON.stringify({version: 5, status: "pending", counts: null, oracle: null,
  compiled: {functions: 1, expected: 29, unavailable: 0, runtime_declined: 0, timeouts},
  refusals: [], disagreements: [], aborts: ["the program exited 134 after answering every case: nts: abort"], incomplete: [], error: null}));

test("the C examples and rc steps refuse a pending fixture that aborts after every answer", async () => {
  const pending = pendingAbort(0);
  const clean = decodeCheck("json-v1", 0, JSON.stringify({...pending.report!, aborts: []}));
  const recorded = decodeCheck("json-v1", 1, JSON.stringify({...pending.report!, status: "aborted", compiled: null,
    counts: {...Object.fromEntries(COUNT_NAMES.map(count => [count, 0])), programs: 0, functions: 1, expected: 29, compared: 29, aborts: 1},
    oracle: {expected: 29, received: 29, complete: true}}));
  for (const mode of ["programs", "rc"] as const) {
    const kept = await cBatch(mode, [["control", agrees], ["new", clean]]);
    assert.equal(kept.status, 0, `${mode}: ${kept.stdout}${kept.stderr}`);
    assert.match(kept.stdout, /pending: tests\/programs\/new is not recorded/);
    const aborted = await cBatch(mode, [["control", agrees], ["new", pending]]);
    assert.equal(aborted.status, 1, `${mode}: ${aborted.stdout}${aborted.stderr}`);
    assert.match(aborted.stdout, /DIS {2}new: the compiled program aborted before its record: the program exited 134 after answering every case/);
    const compared = await cBatch(mode, [["control", agrees], ["new", recorded]]);
    assert.equal(compared.status, 1);
    const step = mode === "programs" ? "examples" : "rc";
    const identity = framedFailureIdentity(step, aborted.stdout);
    assert.equal(identity?.length, 1);
    assert.deepEqual(identity, framedFailureIdentity(step, compared.stdout));
    const timed = await cBatch(mode, [["control", agrees], ["new", pendingAbort(1)]]);
    assert.equal(timed.status, 1, `${mode}: ${timed.stdout}${timed.stderr}`);
    assert.match(timed.stdout, /DIS {2}new: the compiled program aborted before its record, beside 1 timed-out case\(s\): the program exited 134/);
    // A run whose every case declined is red there, and its log says so, not that its record is missing.
    const declinedAll = await cBatch(mode, [["clean", agrees], ["new", decodeCheck("json-v1", 0, JSON.stringify({version: 5, status: "pending",
      counts: null, oracle: null, compiled: {functions: 1, expected: 29, unavailable: 0, runtime_declined: 29, timeouts: 0},
      refusals: [], disagreements: [], aborts: [], incomplete: [], error: null}))]]);
    assert.equal(declinedAll.status, 1);
    assert.match(declinedAll.stdout, /DIS {2}new: every one of 29 compiled cases declined before its record \(29 runtime declines, 0 without compiled bindings\)/);
    assert.doesNotMatch(declinedAll.stdout, /DIS {2}new: no oracle record yet/);
  }
});
