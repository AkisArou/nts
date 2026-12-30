import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { COUNT_DRIVER_ENTRY as PROBE_DRIVER_ENTRY } from "./count-probe-launcher.ts";
import { COUNT_DRIVER_ENTRY, COUNT_DRIVER_PATHS, countAcceptanceDriverProblems, countDriverIdentity, countDriverListing, driverIdentityOf, fullCheckCulpritRevert } from "./count-driver-identity.ts";
import { composeReverts, Git, LANDING_SPAN } from "../full-check/git.ts";
import { inventories } from "../landing/git.ts";
import { Queue, readLandedSpan } from "../landing/queue.ts";
import { scratchRepo } from "../landing/scratch-repo.ts";
import { compareCounts, verdictOf, type CountAcceptance, type VerifiedDriver } from "../records/native-counts.ts";
import { gitArguments } from "../gate/git-arguments/main.ts";
import { recordPath } from "../differential/oracle-record-paths.ts";
import { censusRecord } from "../records/memory-census-paths.ts";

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

test("#1492 preserves the native identity for the exact ScriptC adapter blobs", () => {
  const before = countDriverListing(ROOT, "9d9e2ec127044e157036a131ae162baafc1e7f06");
  const adapters = [
    ["tooling/bench/host-columns.ts", "25eda09968f4ca8d6edc2a9211c6cbea0fbdfcdb", "3ea2bb8ae889fadabb8dd5cf76e037d8017f49d8"],
    ["tooling/bench/src/capture.rs", "1a990832385860baf214702bd96f38680661180f", "8db29b0eb3b9e0db1373bd7b7f751b71c9420c91"],
    ["tooling/bench/src/main.rs", "53b81b24109b04c24a215d8d1b55d54c624532c1", "315d7729e89ff2b577082f0143e97754e978477b"],
  ] as const;
  const entry = (path: string, blob: string) => `100644 blob ${blob}\t${path}\n`;
  let after = before;
  for (const [path, old, updated] of adapters) {
    assert.ok(after.includes(entry(path, old)));
    after = after.replace(entry(path, old), entry(path, updated));
  }
  const identity = driverIdentityOf(before, MEASURED_TOOLS);
  assert.equal(driverIdentityOf(after, MEASURED_TOOLS), identity);
  for (const [path, old, updated] of adapters) {
    const bytes = execFileSync("git", gitArguments(["cat-file", "blob", updated]), { cwd: ROOT });
    bytes[0] = bytes[0]! ^ 1;
    const edited = execFileSync("git", gitArguments(["hash-object", "--stdin"]), { cwd: ROOT, input: bytes, encoding: "utf8" }).trim();
    assert.notEqual(driverIdentityOf(after.replace(entry(path, updated), entry(path, edited)), MEASURED_TOOLS), identity);
    const other = "tooling/bench/src/other.rs";
    assert.notEqual(driverIdentityOf(after + entry(other, updated), MEASURED_TOOLS),
      driverIdentityOf(after + entry(other, old), MEASURED_TOOLS));
  }
});

test("#1478 preserves the native identity for nts-bench naming the string limit at its default", () => {
  // f67f263a97 is #1478's base, counted with #1492's main.rs blob.
  const before = countDriverListing(ROOT, "f67f263a97a54c58b6ad2c3a12a87b2be324ea8b");
  const path = "tooling/bench/src/main.rs", old = "315d7729e89ff2b577082f0143e97754e978477b", updated = "9dc72836e4f09b1da704abd8dd18cf8c7be69c26";
  const entry = (blob: string) => `100644 blob ${blob}\t${path}\n`;
  assert.ok(before.includes(entry(old)));
  const after = before.replace(entry(old), entry(updated));
  const identity = driverIdentityOf(before, MEASURED_TOOLS);
  assert.equal(driverIdentityOf(after, MEASURED_TOOLS), identity);
  const bytes = execFileSync("git", gitArguments(["cat-file", "blob", updated]), { cwd: ROOT });
  bytes[0] = bytes[0]! ^ 1;
  const edited = execFileSync("git", gitArguments(["hash-object", "--stdin"]), { cwd: ROOT, input: bytes, encoding: "utf8" }).trim();
  assert.notEqual(driverIdentityOf(after.replace(entry(updated), entry(edited)), MEASURED_TOOLS), identity);
});

const acceptance = (driver: string, path = "benchmarks/cases/fib"): CountAcceptance => ({
  path, backend: "c", instructions: 100, reps: 1, source: "a".repeat(64), driver, commit: "b".repeat(40),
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
  assert.match(stale[0]!, /count acceptance benchmarks\/cases\/fib \(c\), approval #1 \(a decision\).* names the count driver [0-9a-f]{12} this change replaces with [0-9a-f]{12}; in this change, retire it if the rise is gone, or re-base it to [0-9a-f]{64} with fresh counts of verified and the candidate: verified d{40}'s snapshot records driver [0-9a-f]{12}, so comparable rows are recounted at the new driver/);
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
  assert.match(stranded({ revision, driver: recorded }), new RegExp(`re-base it to ${a} with fresh counts of verified and the candidate: verified ${revision}'s snapshot records driver ${recorded.slice(0, 12)}, so comparable rows are recounted at the new driver`));
  assert.match(stranded({ error: "no verified" }), new RegExp(`re-base it to ${a} with fresh counts of verified and the candidate \\(verified's count driver is unknown: no verified\\)$`));
});

test("benchmark approvals accept the receipt-backed driver span with current generated inventories", t => {
  const repo = scratchRepo(t, "driver-revert-span"), git = new Git(repo.root, repo.env);
  const driver = "tooling/bench/src/main.rs";
  const inventory = (value: string) => Object.fromEntries(inventories.map(path => [path, value + "\n"]));
  const parent = repo.commit({ [COUNT_DRIVER_ENTRY]: "// driver\n", [driver]: "base\n", ...inventory("accepted") }, "accepted driver");
  const a = repo.commit({ [driver]: "first change\n" }, "first driver change");
  const b = repo.commit({ [driver]: "second change\n", ...inventory("driver landing") }, "finish driver landing");
  const main = repo.commit(inventory("later inventory publication"), "regenerate only");
  const run = "/runs/red";
  const span = { parent, tip: b, commits: [a, b] };
  const message = (_culprit: string, commits: readonly string[]) =>
    `Revert "driver"\n\n${commits.map(sha => `This reverts commit ${sha}.\n`).join("")}\nFull-check-run: ${run}\nFull-check-step: native-counts\n${LANDING_SPAN}${parent} ${b}\n`;
  const made = composeReverts(git, main, [a], message, undefined, new Map([[a, span]]));
  assert.ok("commit" in made);
  const home = join(repo.dir, "queue"), queue = new Queue(home), lookup = (sha: string) => readLandedSpan(sha, home);
  const read = () => fullCheckCulpritRevert(repo.root, made.commit, main, lookup);
  const unrecorded = read();
  assert.ok(unrecorded && "refused" in unrecorded);
  assert.match(unrecorded.refused, /span does not match one landed receipt/);
  queue.submit(b);
  queue.answer(queue.take()!, { state: "landed", message: "landed", base: parent, tip: b, commits: [a, b] });
  const verified = read();
  assert.deepEqual(verified, { revert: { culprit: a, run } });
  assert.ok(verified && "revert" in verified);
  const accepted = countDriverListing(repo.root, main), candidate = countDriverListing(repo.root, made.commit);
  const tools = () => MEASURED_TOOLS, approval = acceptance(driverIdentityOf(accepted, tools()));
  const counts = countAcceptanceDriverProblems({ accepted, candidate, acceptances: [approval], tools,
    verified: () => ({ revision: parent, driver: driverIdentityOf(candidate, tools()) }), revert: verified.revert });
  assert.deepEqual(counts.problems, []);
  assert.equal(counts.stranded.length, 1);
  for (const path of inventories) assert.equal(git.run(["show", `${made.commit}:${path}`]), "later inventory publication");

  const forged = repo.commit({ [driver]: "unrelated driver change\n" }, message(a, [a, b]));
  const forgedClaim = fullCheckCulpritRevert(repo.root, forged, main, lookup);
  assert.ok(forgedClaim && "refused" in forgedClaim);
  assert.match(forgedClaim.refused, /but its tree is not accepted main .* with the landing span's diff reversed/);
});

test("a culprit revert that leaves a deleted census record absent verifies; one that restores it or drops another file does not", t => {
  const repo = scratchRepo(t, "census-revert"), git = new Git(repo.root, repo.env);
  const census = censusRecord("objects"), counts = recordPath("tests/programs/views");
  repo.commit({ source: "good\n", kept: "kept\n", [census]: "{\"identity\":\"before\"}\n", [counts]: "{}\n" }, "accepted records");
  const culprit = repo.commit({ source: "red\n", [census]: null, [counts]: null }, "culprit re-requests its records");
  const main = repo.commit({ later: "later\n" }, "later landing");
  const run = "/runs/red";
  const message = `Revert "culprit"\n\nThis reverts commit ${culprit}.\n\nFull-check-run: ${run}\nFull-check-step: integrity-runtime\n`;
  const made = composeReverts(git, main, [culprit], () => message);
  assert.ok("commit" in made, JSON.stringify(made));
  const files = git.run(["ls-tree", "-r", "--name-only", made.commit]).split("\n");
  assert.ok(!files.includes(census) && !files.includes(counts) && files.includes("kept"));
  const none = () => undefined;
  assert.deepEqual(fullCheckCulpritRevert(repo.root, made.commit, main, none), { revert: { culprit, run } });

  const forge = (files: Record<string, string | null>) => {
    git.run(["checkout", "-q", "--detach", made.commit]);
    return repo.commit(files, message);
  };
  // The shape the landing refused: the record back at its culprit's parent identity.
  for (const forged of [forge({ [census]: "{\"identity\":\"before\"}\n" }), forge({ kept: null }), forge({ later: null })]) {
    const claim = fullCheckCulpritRevert(repo.root, forged, main, none);
    assert.ok(claim && "refused" in claim, forged);
    assert.match(claim.refused, /but its tree is not accepted main .* with that commit's diff reversed/);
  }
});

test("after a revert restores verified's driver, a stranded approval stays red until it is re-based there with a fresh count", () => {
  // Verified's snapshot is at driver A. An approval at driver B was measured
  // after verified, under the culprit's driver; the revert restores A, so the
  // row is compared with verified's again and the approved rise is a rise.
  const path = "benchmarks/cases/fib", source = "a".repeat(64), A = "1".repeat(64), B = "2".repeat(64);
  const evidence = "fresh count at the restored driver\n", read = () => Buffer.from(evidence);
  const sha256 = createHash("sha256").update(evidence).digest("hex");
  const approvalAt = (driver: string, instructions: number): CountAcceptance => ({ ...acceptance(driver, path), source, instructions, sha256 });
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
