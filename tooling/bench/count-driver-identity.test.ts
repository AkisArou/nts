import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { COUNT_DRIVER_ENTRY as PROBE_DRIVER_ENTRY } from "./count-probe-launcher.ts";
import { COUNT_DRIVER_ENTRY, COUNT_DRIVER_PATHS, countAcceptanceDriverProblems, countDriverIdentity, countDriverListing, driverIdentityOf } from "./count-driver-identity.ts";
import { compareCounts, verdictOf, type CountAcceptance, type VerifiedDriver } from "../records/native-counts.ts";

const ROOT = fileURLToPath(new URL("../..", import.meta.url));
// The host tools under which the full check measured these identities.
const MEASURED_TOOLS = { clang: "clang version 23.1.5", perf: "perf version 7.3.4-1" };

test("the driver's declared paths are the ones every recorded identity listed", () => {
  assert.deepEqual([...COUNT_DRIVER_PATHS], ["tooling/bench/src", "tooling/bench/Cargo.toml", "tooling/bench/count-driver.ts", "tooling/bench/host-columns.ts", "benchmarks/common"]);
  assert.equal(COUNT_DRIVER_ENTRY, PROBE_DRIVER_ENTRY);
});

test("the identity is unchanged by its move: #1420's parent and #1420 keep the identities the acceptances name", () => {
  // 3aa670f26c is #1420, which changed tooling/bench/src; its parent counted
  // with the driver the #1129 acceptances name.
  assert.equal(countDriverIdentity(ROOT, "3aa670f26c7a70119bbc57e80b07e698177f5625^", MEASURED_TOOLS), "04d81548deb8e344b4e646cf0da8495a5edf2a6e9cc725610cdf423c9cedaa0d");
  assert.equal(countDriverIdentity(ROOT, "3aa670f26c7a70119bbc57e80b07e698177f5625", MEASURED_TOOLS), "031a815f4a847bf44986545ee50afc1f35c8dbc957f3ef67e99d7998de5f3cce");
  const listing = countDriverListing(ROOT, "3aa670f26c7a70119bbc57e80b07e698177f5625");
  assert.equal(driverIdentityOf(listing, MEASURED_TOOLS), "031a815f4a847bf44986545ee50afc1f35c8dbc957f3ef67e99d7998de5f3cce");
});

const acceptance = (driver: string, path = "benchmarks/cases/fib"): CountAcceptance => ({
  path, backend: "c", perOp: 100, source: "a".repeat(64), driver, commit: "b".repeat(40),
  evidence: "~/.cache/nts-scratch/1/count.log", sha256: "c".repeat(64), decision: "a decision", issue: 1,
});
const revision = "d".repeat(40);

test("a driver change fails each acceptance left at accepted main's identity, and passes once it does what verified's driver asks", () => {
  const blob = (digit: string) => digit.repeat(40);
  const main = `100644 blob ${blob("1")}\ttooling/bench/count-driver.ts\n100644 blob ${blob("2")}\ttooling/bench/src/main.rs\n`;
  const changed = main.replace(blob("2"), blob("3"));
  const tools = { clang: "clang fixture", perf: "perf fixture" };
  const before = driverIdentityOf(main, tools), after = driverIdentityOf(changed, tools), older = "e".repeat(64);
  assert.notEqual(before, after);
  let ran = 0, read = 0;
  const host = () => { ran++; return tools; };
  const problems = (acceptances: CountAcceptance[], candidate = changed) => {
    const result = countAcceptanceDriverProblems({ candidate, accepted: main, verified: () => { read++; return { revision, driver: before }; }, acceptances, tools: host });
    assert.deepEqual(result.stranded, [], "an ordinary change strands nothing");
    return result.problems;
  };

  const stale = problems([acceptance(before), acceptance(older, "benchmarks/cases/absorbed")]);
  assert.equal(stale.length, 1);
  assert.match(stale[0]!, /count acceptance benchmarks\/cases\/fib \(c\), approval #1 \(a decision\).* names the count driver [0-9a-f]{12} this change replaces with [0-9a-f]{12}; in this change, retire it: verified d{40}'s snapshot records driver [0-9a-f]{12}, so every row is recorded fresh/);
  assert.ok(stale[0]!.includes(before.slice(0, 12)) && stale[0]!.includes(after.slice(0, 12)));
  assert.deepEqual(problems([acceptance(after), acceptance(older, "benchmarks/cases/absorbed")]), [], "a later approval at the new identity is not left behind");
  assert.deepEqual(problems([acceptance(older, "benchmarks/cases/absorbed")]), [], "retired");
  assert.equal(ran, 3);
  // A change back to verified's driver: rows are compared again, so the row is re-based.
  const back = countAcceptanceDriverProblems({ candidate: changed, accepted: main, verified: () => ({ revision, driver: after }), acceptances: [acceptance(before)], tools: () => tools });
  assert.match(back.problems[0]!, new RegExp(`; in this change, re-base it to ${after} with a fresh count at that driver: verified ${revision}'s snapshot records driver ${after.slice(0, 12)}, so its rows are compared again$`));

  assert.deepEqual(problems([acceptance(before)], main), [], "an unchanged driver accepts every row");
  assert.equal(ran, 3, "equal listings decide without running a host tool");
  assert.equal(read, 1, "only a stranded approval requires the verified snapshot");
});

test("a full-check culprit revert passes and names, for each acceptance it strands, the remedy verified's driver asks", () => {
  const blob = (digit: string) => digit.repeat(40);
  // Accepted main carries the culprit's driver B; the revert restores A.
  const main = `100644 blob ${blob("1")}\ttooling/bench/count-driver.ts\n100644 blob ${blob("2")}\ttooling/bench/src/main.rs\n`;
  const reverted = main.replace(blob("2"), blob("3"));
  const tools = { clang: "clang fixture", perf: "perf fixture" };
  const b = driverIdentityOf(main, tools), a = driverIdentityOf(reverted, tools);
  const recorded = driverIdentityOf(reverted, { ...tools, clang: "older clang fixture" });
  const older = "e".repeat(64), culprit = "f".repeat(40);
  const stranded = (verified: VerifiedDriver) => {
    const result = countAcceptanceDriverProblems({ candidate: reverted, accepted: main, verified: () => verified, tools: () => tools,
      acceptances: [acceptance(b), acceptance(older, "benchmarks/cases/absorbed")], revert: { culprit, run: "/runs/core" } });
    assert.deepEqual(result.problems, []);
    assert.equal(result.stranded.length, 1);
    assert.match(result.stranded[0]!, new RegExp(`count acceptance benchmarks/cases/fib \\(c\\), approval #1 \\(a decision\\).* stays at the count driver ${b.slice(0, 12)} this full-check revert of f{12} replaces with ${a.slice(0, 12)}; native counts stay red on it until f{12}'s reopened task does what it owes: `));
    return result.stranded[0]!;
  };
  // The usual revert: verified never passed the culprit, so its snapshot is at A.
  assert.match(stranded({ revision, driver: a }), new RegExp(`re-base it to ${a} with a fresh count at that driver: verified ${revision}'s snapshot records driver ${a.slice(0, 12)}, so its rows are compared again$`));
  assert.match(stranded({ revision, driver: recorded }), new RegExp(`retire it: verified ${revision}'s snapshot records driver ${recorded.slice(0, 12)}, so every row is recorded fresh`));
  assert.match(stranded({ error: "no verified" }), new RegExp(`re-base it to ${a} with a fresh count at that driver if verified's snapshot is at it, and retire it otherwise \\(verified's count driver is unknown: no verified\\)$`));
});

test("after a revert restores verified's driver, a stranded approval stays red until it is re-based there with a fresh count", () => {
  // Verified's snapshot is at driver A. An approval at driver B was measured
  // after verified, under the culprit's driver; the revert restores A, so the
  // row is compared with verified's again and the approved rise is a rise.
  const path = "benchmarks/cases/fib", source = "a".repeat(64), A = "1".repeat(64), B = "2".repeat(64);
  const evidence = "fresh count at the restored driver\n", read = () => Buffer.from(evidence);
  const sha256 = createHash("sha256").update(evidence).digest("hex");
  const approvalAt = (driver: string, perOp: number): CountAcceptance => ({ ...acceptance(driver, path), source, perOp, sha256 });
  const counted = (instructions: number) => ({ kind: "counted" as const, instructions, reps: 10 });
  const compare = (acceptances: CountAcceptance[]) => compareCounts({
    backend: "c", revision: "d".repeat(40), band: 1, acceptances, readEvidence: read,
    base: { metadata: { version: 1, backend: "c", revision: "c".repeat(40) },
      rows: [{ path, value: { source, driver: A, commit: "c".repeat(40), instructions: 10_000_000, reps: 10 } }] },
    identities: new Map([[path, { source, driver: A }]]),
    observations: new Map([[path, counted(10_500_000)]]), repeats: new Map([[path, counted(10_500_002)]]) });
  const stranded = compare([approvalAt(B, 1_050_000)]);
  assert.equal(verdictOf([stranded]), "fail");
  assert.match(stranded.droppedAcceptances[0]!.text, /driver identity changed/);
  assert.deepEqual(stranded.rose.map(line => line.path), [path], "the approved rise is unapproved at the restored driver");
  assert.equal(verdictOf([compare([])]), "fail", "retiring it leaves the rise red");
  const rebased = compare([approvalAt(A, 1_050_000)]);
  assert.equal(verdictOf([rebased]), "pass");
  assert.deepEqual(rebased.acceptedRises.map(line => line.path), [path]);
});
