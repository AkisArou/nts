import assert from "node:assert/strict";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { COUNT_DRIVER_ENTRY as PROBE_DRIVER_ENTRY } from "./count-probe-launcher.ts";
import { COUNT_DRIVER_ENTRY, COUNT_DRIVER_PATHS, countAcceptanceDriverProblems, countDriverIdentity, countDriverListing, driverIdentityOf } from "./count-driver-identity.ts";
import type { CountAcceptance } from "../records/native-counts.ts";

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

test("a driver change fails each acceptance left at accepted main's identity, and passes once it is retired", () => {
  const blob = (digit: string) => digit.repeat(40);
  const main = `100644 blob ${blob("1")}\ttooling/bench/count-driver.ts\n100644 blob ${blob("2")}\ttooling/bench/src/main.rs\n`;
  const changed = main.replace(blob("2"), blob("3"));
  const tools = { clang: "clang fixture", perf: "perf fixture" };
  const before = driverIdentityOf(main, tools), after = driverIdentityOf(changed, tools), older = "e".repeat(64);
  assert.notEqual(before, after);
  let ran = 0;
  const host = () => { ran++; return tools; };
  const problems = (acceptances: CountAcceptance[], candidate = changed) => {
    const result = countAcceptanceDriverProblems({ candidate, accepted: main, acceptances, tools: host });
    assert.deepEqual(result.stranded, [], "an ordinary change strands nothing");
    return result.problems;
  };

  const stale = problems([acceptance(before), acceptance(older, "benchmarks/cases/absorbed")]);
  assert.equal(stale.length, 1);
  assert.match(stale[0]!, /count acceptance benchmarks\/cases\/fib \(c\), approval #1 \(a decision\).* names the count driver [0-9a-f]{12} this change replaces with [0-9a-f]{12}: .*no approval at either identity is consulted and the fresh row already holds its rise: retire it in this change/);
  assert.ok(stale[0]!.includes(before.slice(0, 12)) && stale[0]!.includes(after.slice(0, 12)));
  assert.deepEqual(problems([acceptance(after), acceptance(older, "benchmarks/cases/absorbed")]), [], "a later approval at the new identity is not left behind");
  assert.deepEqual(problems([acceptance(older, "benchmarks/cases/absorbed")]), [], "retired");
  assert.equal(ran, 3);

  assert.deepEqual(problems([acceptance(before)], main), [], "an unchanged driver accepts every row");
  assert.equal(ran, 3, "equal listings decide without running a host tool");
});

test("a full-check culprit revert passes and names each acceptance it strands at the reverted identity", () => {
  const blob = (digit: string) => digit.repeat(40);
  const main = `100644 blob ${blob("1")}\ttooling/bench/count-driver.ts\n100644 blob ${blob("2")}\ttooling/bench/src/main.rs\n`;
  const reverted = main.replace(blob("2"), blob("3"));
  const tools = { clang: "clang fixture", perf: "perf fixture" };
  const before = driverIdentityOf(main, tools), older = "e".repeat(64), culprit = "f".repeat(40);
  const result = countAcceptanceDriverProblems({ candidate: reverted, accepted: main, tools: () => tools,
    acceptances: [acceptance(before), acceptance(older, "benchmarks/cases/absorbed")], revert: { culprit, run: "/runs/core" } });
  assert.deepEqual(result.problems, []);
  assert.equal(result.stranded.length, 1);
  assert.match(result.stranded[0]!, /count acceptance benchmarks\/cases\/fib \(c\), approval #1 \(a decision\).* stays at the count driver [0-9a-f]{12} this full-check revert of f{12} replaces with [0-9a-f]{12}: the full check's native counts judge it, and f{12}'s reopened task owns retiring it/);
});
