import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { test, type TestContext } from "node:test";
import { testScratch } from "../gate/test-scratch.ts";
import { fixtureContract } from "../gate/verdict-contract-fixture.ts";
import { contractIdentity, type VerdictContract } from "../gate/verdict-contract.ts";
import { readLandingVerdict, verdictPath } from "../landing/verdict.ts";
import { listedIn } from "../records/pending.ts";
import { writePartsReceipt } from "./core-parts.ts";
import { measureWithLanding, partsOwed, receiptHome } from "./landing-verdict.ts";
import { TOOLING_RAW_LOG, verdictOf, type Measurement } from "./measure.ts";
import { repository } from "./repository-fixture.ts";

type PartOptions = { verdicts?: Record<string, string>; files?: string[]; commit?: string; dirty?: number; canonical?: boolean; compiler?: string;
  contract?: VerdictContract; logs?: Record<string, string>; interrupted?: string; runs?: string };

/** One commit with three tooling test files, and a writer of run folders as a gate leaves them. */
function fixture(t: TestContext) {
  const repo = repository(t);
  const base = repo.commit({ "src.txt": "base" }, "base");
  const commit = repo.commit({ "tooling/a.test.ts": "a", "tooling/b.test.ts": "b", "tooling/gate/c.test.ts": "c", "tooling/not-a-test.ts": "d" }, "measured in parts");
  const runs = new Map<string, string>();
  const part = (machine: string, steps: string[], options: PartOptions = {}): string => {
    const run = join(options.runs ?? repo.layout.runs, `part-${machine}`);
    mkdirSync(run, { recursive: true });
    for (const step of steps) writeFileSync(join(run, step + ".log"), options.logs?.[step] ?? "");
    if (options.files) writeFileSync(join(run, TOOLING_RAW_LOG), [`tooling files: ${options.files.length} in 2.0 s; their walls sum to 2.0 s`,
      ...options.files.map(file => `tooling file     1.0 s from      0.1 s  ${file}`), ""].join("\n"));
    writeFileSync(join(run, "summary.json"), JSON.stringify({ schema: 1, environment: { canonical: options.canonical ?? true },
      identities: { commit: options.commit ?? commit, dirty: options.dirty ?? 0, nts: { sha256: options.compiler ?? "c".repeat(64) } },
      ...(options.interrupted ? { interrupted: options.interrupted } : {}),
      steps: steps.map(name => ({ name, verdict: options.verdicts?.[name] ?? "PASS", cpu: 10, wall: 3 })) }));
    writeFileSync(join(run, "verdict-contract.json"), JSON.stringify(options.contract ?? fixtureContract()));
    runs.set(machine, run);
    return run;
  };
  const write = () => writePartsReceipt(repo.layout, repo.git, commit, runs);
  const read = (requested: string[]) => readLandingVerdict(repo.layout.home, commit, repo.git.run(["rev-parse", commit + "^{tree}"]), fixtureContract(), requested);
  return { repo, base, commit, runs, part, write, read, receipt: verdictPath(repo.layout.home, commit) };
}

const ALL = ["tooling/a.test.ts", "tooling/b.test.ts", "tooling/gate/c.test.ts"];
const FULL = ["build", "native-counts", "tests", "examples", "benches", "tooling"];

test("equal parts make one receipt that names each step's machine, run and summary, and leaves the rest to this machine", t => {
  const f = fixture(t);
  const here = f.part("here", ["build", "native-counts", "benches", "tooling"], { files: ALL.slice(0, 1) });
  const other = f.part("other", ["build", "tests", "tooling"], { files: ALL.slice(1), logs: { tests: "pending: new-case is not recorded in results/examples.tsv yet\n" } });
  f.write();
  const plan = f.read(FULL);
  assert.deepEqual(plan.reused.map(step => step.outcome.name).sort(), ["benches", "tests", "tooling"]);
  assert.deepEqual(plan.execute, ["build", "native-counts", "examples"], "the binaries, the count snapshot and a step no part ran are this machine's");
  const origin = (machine: string, run: string) => ({ machine, run, summary_sha256: createHash("sha256").update(readFileSync(join(run, "summary.json"))).digest("hex") });
  const measured = Object.fromEntries(plan.reused.map(step => [step.outcome.name, (step.outcome as { measured?: unknown }).measured]));
  assert.deepEqual(measured, { benches: [origin("here", here)], tests: [origin("other", other)], tooling: [origin("here", here), origin("other", other)] });

  // The core's own summary then keeps the origins and the notices, and is green once the rest is.
  const run = join(f.repo.layout.runs, "core"), executed: string[][] = [];
  const result = measureWithLanding({ home: receiptHome(f.repo.layout, f.commit, "/no-landing"), commit: f.commit, tree: plan.receipt!.tree, contract: fixtureContract(),
    requested: FULL, evidenceRun: join(f.repo.layout.runs, "evidence"), log: () => {}, measure: (steps): Measurement => {
      executed.push([...steps]);
      mkdirSync(run);
      const outcomes = Object.fromEntries(steps.map(name => [name, "PASS" as const]));
      writeFileSync(join(run, "summary.json"), JSON.stringify({ identities: { commit: f.commit }, environment: { canonical: true }, steps: steps.map(name => ({ name, verdict: "PASS", cpu: 1, wall: 1 })) }));
      return { commit: f.commit, run, steps: outcomes, reasons: {}, verdict: verdictOf(outcomes) };
    } });
  assert.deepEqual(executed, [["build", "native-counts", "examples"]]);
  assert.equal(result.verdict, "green");
  assert.equal(listedIn(run).pending[0]?.name, "new-case");
  const summary = JSON.parse(readFileSync(join(run, "summary.json"), "utf8"));
  assert.deepEqual(summary.steps.find((row: { name: string }) => row.name === "tests").measured, [origin("other", other)]);
});

const altered = (): VerdictContract => {
  const { environment } = fixtureContract(), changed = { ...environment, inputs: { ...environment.inputs, "third_party/test262": "another-corpus" } };
  return { version: 1, identity: contractIdentity(changed), environment: changed };
};
for (const [name, options, refusal] of [
  ["another commit", { commit: "d".repeat(40) }, /its commit is d{40}, not/],
  ["a tree with changes", { dirty: 2 }, /its tree had 2 changed file/],
  ["overrides", { canonical: false }, /it ran with overrides/],
  ["another compiler", { compiler: "e".repeat(64) }, /its compiler is e{64}, this machine's is c{64}/],
  ["another corpus", { contract: altered() }, /its verdict contract differs from this machine's in inputs\.third_party\/test262$/],
  ["an altered contract", { contract: { ...altered(), identity: fixtureContract().identity } }, /its verdict contract is invalid/],
  ["an interrupted run", { interrupted: "signal SIGTERM" }, /the run was interrupted: signal SIGTERM/],
] satisfies [string, PartOptions, RegExp][]) test(`a part with ${name} writes no receipt`, t => {
  const f = fixture(t);
  f.part("here", ["benches"]);
  f.part("other", ["tests"], options);
  assert.throws(f.write, refusal);
  assert.equal(existsSync(f.receipt), false);
});

test("a run folder outside this machine's own runs writes no receipt", t => {
  const f = fixture(t);
  f.part("here", ["benches"]);
  f.part("other", ["tests"], { runs: testScratch(t, "core-parts-elsewhere") });
  assert.throws(f.write, /is not a run folder in .*copy it there first/);
  assert.equal(existsSync(f.receipt), false);
});

test("parts without this machine's own write no receipt", t => {
  const f = fixture(t);
  f.part("other", ["tests"]);
  assert.throws(f.write, /no part of this machine/);
});

test("a red step runs here, even when another part passed it", t => {
  const f = fixture(t);
  f.part("here", ["benches", "tests"]);
  const other = f.part("other", ["tests", "examples", "llvm", "native-counts"], { verdicts: { tests: "FAIL", llvm: "INSTRUMENT", "native-counts": "FAIL" } });
  f.write();
  const plan = f.read(["tests", "examples", "benches", "llvm"]);
  assert.deepEqual(plan.execute, ["tests", "llvm"]);
  assert.deepEqual(plan.receipt!.deferred, [{ step: "tests", why: `red on other (FAIL); log ${join(other, "tests.log")}` },
    { step: "llvm", why: `held on other (INSTRUMENT); log ${join(other, "llvm.log")}` },
    { step: "native-counts", why: `red on other (FAIL); log ${join(other, "native-counts.log")}` }], "a red another run does not repeat is never lost");
});

for (const [name, files, others, log] of [
  ["a file no part ran", ALL.slice(0, 1), ALL.slice(2), undefined],
  ["a file the commit does not have", ALL.slice(0, 2), [ALL[2]!, "tooling/d.test.ts"], undefined],
  ["an incomplete report", ALL.slice(0, 2), ALL.slice(2), "tooling files: 2 in 1.0 s\ntooling file     1.0 s from      0.1 s  tooling/gate/c.test.ts\n"],
] satisfies [string, string[], string[], string | undefined][]) test(`tooling runs here whole after ${name}`, t => {
  const f = fixture(t);
  f.part("here", ["tooling", "benches"], { files });
  const other = f.part("other", ["tooling"], { files: others });
  if (log) writeFileSync(join(other, TOOLING_RAW_LOG), log);
  f.write();
  assert.deepEqual(f.read(["tooling", "benches"]).execute, ["tooling"]);
});

test("a receipt with one altered commit supplies nothing", t => {
  const f = fixture(t);
  f.part("here", ["tests", "benches"]);
  f.write();
  assert.deepEqual(f.read(["tests", "benches"]).execute, []);
  const receipt = JSON.parse(readFileSync(f.receipt, "utf8"));
  writeFileSync(f.receipt, JSON.stringify({ ...receipt, commit: f.base }));
  const plan = f.read(["tests", "benches"]);
  assert.deepEqual(plan.execute, ["tests", "benches"]);
  assert.match(plan.reason!, /Git identity differs/);
});

test("the receipt owed a core is the newest on main beyond verified", t => {
  const f = fixture(t), { git, layout } = f.repo;
  const later = f.repo.commit({ "src.txt": "later" }, "later");
  const receipt = (commit: string) => { mkdirSync(join(layout.home, "verdicts"), { recursive: true }); writeFileSync(verdictPath(layout.home, commit), "{}"); };
  assert.equal(partsOwed(layout, git, later, f.base), undefined);
  receipt(f.commit);
  assert.equal(partsOwed(layout, git, later, f.base), f.commit);
  assert.equal(partsOwed(layout, git, later, null), undefined);
  assert.equal(partsOwed(layout, git, later, f.commit), undefined, "already verified");
  assert.equal(partsOwed(layout, git, f.base, f.base), undefined, "not on main");
  receipt(later);
  assert.equal(partsOwed(layout, git, later, f.base), later);
});
