import assert from "node:assert/strict";
import { existsSync, mkdirSync, readFileSync, symlinkSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { API } from "typescript/sync";
import { copyModuleClosure } from "../gate/module-closure-fixture.ts";
import { SourceFacts } from "../gate/source-facts.ts";
import { fileInput } from "../gate/reader-inputs/main.ts";
import { generatedJavaScript } from "../gate/generated-javascript.ts";
import { FULL_GATE_RECORD } from "../gate/full-gate-census.ts";
import { TOOLING_DIAGNOSTICS, TOOLING_PROJECT, serializeDiagnosticRecord } from "../gate/tooling-type-records.ts";
import { INVENTORY_POLICY, INVENTORY_POLICY_STEPS, type InventoryPolicy } from "../gate/landing-inventory-output.ts";
import { testEnvironmentHandoff } from "../gate/test-environment.ts";
import { fixtureContract } from "../gate/verdict-contract-fixture.ts";
import {ownMemory} from '../gate/test-memory.ts';
import {fixtureToolingSlice} from '../gate/tooling-slice-fixture.ts';
import {hostEnvironment} from '../gate/host-environment.ts';
import { nodeInstallation } from "../gate/toolchain-fixture.ts";
import { scratchRepo } from "../landing/scratch-repo.ts";
import { inventoryPolicyPath } from "../landing/inventories.ts";
import { replaceOnce } from "../landing/lock-fixture.ts";
import { recordLandingFixture } from "../landing/verdict-fixture.ts";
import { verdictPath } from "../landing/verdict.ts";
import { cachedCensusRevert, pinnedGate } from "./measure.ts";
import { composeReverts, Git, type RevertRange } from "./git.ts";
import { candidateEnvironmentFixture } from "./run-environment-fixture.ts";
import { layout } from "./state.ts";

const PINNED_FIXTURE = `#!/bin/sh
if [ -n "$NTS_GATE_SETUP_ONLY" ]; then
  mkdir -p "$NTS_GATE_TREE"
  git --no-optional-locks archive "$1" | tar -x -C "$NTS_GATE_TREE"
  [ -e "$NTS_GATE_TREE/.git" ] || ln -s "$PWD/.git" "$NTS_GATE_TREE/.git"
  exit 0
fi
[ "$1" = --environment-ready ] && shift
exec node "$NTS_GATE_TREE/subject.ts" "$1"
`;

test("the pinned core imports an exact receipt and executes the whole request when its identity differs", t => {
  const repo = scratchRepo(t, "pinned-core-reuse"), paths = layout(repo.dir);
  const installations = join(repo.dir, "installed"), home = join(repo.dir, "landing-home");
  const invocations = join(repo.dir, "executed.jsonl");
  nodeInstallation(installations, process.versions.node, join(repo.dir, "nodes.jsonl"));
  candidateEnvironmentFixture(repo.root);
  repo.git(["add", "-f", "tooling", ".tool-versions"]);
  repo.git(["commit", "-qm", "candidate environment"]);
  const commit = repo.commit({
    "tooling/gate/verdict-contract.ts": `import {writeFileSync} from 'node:fs';writeFileSync(process.argv[2],${JSON.stringify(JSON.stringify(fixtureContract()))});\n`,
    "tooling/gate/pinned.sh": PINNED_FIXTURE,
    "subject.ts": `import {appendFileSync,writeFileSync} from 'node:fs';
const steps=process.env.NTS_GATE_STEPS.split(' ');
appendFileSync(${JSON.stringify(invocations)},JSON.stringify(steps)+'\\n');
writeFileSync(process.env.NTS_GATE_RUN_DIR+'/summary.json',JSON.stringify({
  identities:{commit:process.argv[2]},environment:JSON.parse(process.env.NTS_GATE_ENV_CONTEXT).report,
  verdict:'green',steps:steps.map(name=>({name,verdict:'PASS',cpu:1,wall:1}))
}));\n`,
  }, "private receipt consumer");
  const tree = repo.git(["rev-parse", commit + "^{tree}"]);
  const { slice } = fixtureToolingSlice(t);
  const gate = pinnedGate(paths, repo.root, () => {}, { nodeInstallations: installations, env: { ...hostEnvironment(repo.env), NTS_TOOLING_SLICE: slice }, owned: { ...ownMemory(join(repo.dir,"observations")), NTS_TOOLING_SLICE: slice }, landingHome: home });
  const requested = ["build", "tests", "rustfmt"];
  const run = (label: string) => {
    const result = gate.run(commit, requested, label, undefined, { reuseLanding: true });
    assert.equal(result.verdict, "green", JSON.stringify(result.reasons) + "\n" + readFileSync(join(result.run, "full-check.log"), "utf8"));
    assert.deepEqual(result.steps, { build: "PASS", tests: "PASS", rustfmt: "PASS" });
    return result;
  };
  run("missing");
  const receipt = recordLandingFixture(home, commit, tree, ["build", "tests"]);
  assert.deepEqual(receipt.contract.environment.test_profiles,["nts-dev"],"the landing receipt names the sole test profile");
  const matched = run("matched");
  assert.deepEqual(matched.reused, ["tests"]);
  const summary = JSON.parse(readFileSync(join(matched.run, "summary.json"), "utf8"));
  assert.equal(summary.steps.find((step: { name: string }) => step.name === "tests").origin.commit, commit);
  writeFileSync(verdictPath(home, commit), JSON.stringify({ ...receipt, tree: "e".repeat(40) }));
  run("wrong-tree");
  writeFileSync(verdictPath(home, commit), JSON.stringify({ ...receipt, contract: { ...receipt.contract, identity: "different" } }));
  run("wrong-contract");
  assert.deepEqual(readFileSync(invocations, "utf8").trim().split("\n").map(line => JSON.parse(line)), [
    requested, ["build", "rustfmt"], requested, requested,
  ]);
});

test("a pinned core gives its census policy to gate-inputs and checks the published diagnostic record", async t => {
  const repo = scratchRepo(t, "pinned-core-inventory"), paths = layout(repo.dir);
  const installations = join(repo.dir, "installed");
  const bin = join(installations, process.versions.node, "bin");
  mkdirSync(bin, { recursive: true });
  symlinkSync(process.execPath, join(bin, "node"));
  const checker = "tooling/gate/tooling-types.ts";
  const checkerSource = readFileSync(fileInput(new URL("../gate/tooling-types.ts", import.meta.url)), "utf8");
  const api = new API({ cwd: repo.root });
  const syntax = api.createSourceFile(join(repo.root, checker), checkerSource);
  const declarations = new SourceFacts(checker, checkerSource, syntax.sourceFile).moduleDeclarations();
  syntax.dispose();
  api.close();
  // Keep the production checker and give it a single, private strict project.
  const checkerInputs = { ...declarations, assets: declarations.assets.filter(asset => asset.kind !== "project-config") };
  copyModuleClosure([
    checker, { kind: "file", url: fileInput(new URL("../../tsconfig.base.json", import.meta.url)) },
  ], repo.root, { declarations: new Map([[checker, checkerInputs]]) });
  candidateEnvironmentFixture(repo.root);
  mkdirSync(join(paths.tree, "node_modules"), { recursive: true });
  symlinkSync(dirname(createRequire(import.meta.url).resolve("typescript/package.json")), join(paths.tree, "node_modules/typescript"));
  repo.git(["add", "-f", "--all"]);
  repo.git(["commit", "-qm", "stage checker and candidate environment"]);

  const module = "fixture-types/subject.ts", restored = "restored.ts";
  const record = serializeDiagnosticRecord({ version: 2, projects: {
    [TOOLING_PROJECT]: { modules: [module], counts: {}, source: "sha256:" + "a".repeat(64) },
  } });
  const registry = "tooling/gate/tsconfig.tooling-types.json";
  const solution = JSON.parse(readFileSync(join(repo.root, registry), "utf8"));
  solution.references = [{ ...solution.references[0], population: [{ directory: "fixture-types", recursive: true }] }];
  const clean = repo.commit({
    "tooling/gate/pinned.sh": PINNED_FIXTURE,
    [registry]: JSON.stringify(solution),
    [TOOLING_PROJECT]: JSON.stringify({ extends: "../tsconfig.base.json", compilerOptions: {
      rootDir: "..", types: [], allowJs: true, checkJs: true, composite: false, incremental: false, declaration: false,
      declarationMap: false, emitDeclarationOnly: false, noEmit: true,
    }, files: ["../" + module] }),
    [TOOLING_DIAGNOSTICS]: record,
    [FULL_GATE_RECORD]: JSON.stringify({ version: 2, files: [], policy: [] }),
    [module]: "export const value = 1;\n",
    [restored]: "existing unplaced input\n",
    "fixture-reader.txt": "unplaced\n",
    "subject.ts": generatedJavaScript(`import assert from "node:assert/strict";
import {spawnSync} from "node:child_process";
import {readFileSync,writeFileSync} from "node:fs";
import {join} from "node:path";
import {durableRecord} from "./tooling/gate/durable-record.ts";
import {emitInventory,inventoryPolicy} from "./tooling/gate/landing-inventory-output.ts";
const run = process.env.NTS_GATE_RUN_DIR;
process.env.NTS_GATE_STEP = "gate-inputs";
const census = inventoryPolicy("gate-inputs");
const environment = JSON.parse(process.env.NTS_GATE_ENV_CONTEXT).report;
if (census.observe) {
  const declared = readFileSync(new URL("./fixture-reader.txt", import.meta.url), "utf8").trim() === "declared";
  emitInventory("gate-inputs", JSON.stringify({version: 2, files: declared ? [] : [${JSON.stringify(restored)}], policy: []}), process.env);
  durableRecord(join(run, "summary.json"), {
    identities: {commit: process.argv[2]}, environment, verdict: "green", steps: [{name:"gate-inputs", verdict:"PASS"}],
  });
} else {
assert.equal(census.emit, true);
assert.deepEqual(JSON.parse(census.baseline["gate-inputs"]).files, [${JSON.stringify(restored)}]);
const types = spawnSync(process.execPath, [new URL("./tooling/gate/tooling-types.ts", import.meta.url).pathname], {
  env: {...${testEnvironmentHandoff([INVENTORY_POLICY])}, NTS_GATE_STEP: "tooling-types"}, encoding: "utf8",
});
if (types.error) throw types.error;
writeFileSync(join(run, "tooling-types.log"), types.stdout + types.stderr);
durableRecord(join(run, "summary.json"), {
  identities: {commit: process.argv[2]}, environment,
  verdict: types.status === 0 ? "green" : "red",
  steps: [{name: "gate-inputs", verdict: "PASS"}, {name: "tooling-types", verdict: types.status === 0 ? "PASS" : "FAIL"}],
});
}\n`),
  }, "strict project with a published diagnostic inventory");
  cachedCensusRevert(paths.home, clean, () => ({ files: [restored] }));
  const { slice } = fixtureToolingSlice(t);
  const gate = pinnedGate(paths, repo.root, () => {}, { nodeInstallations: installations,
    env: { ...hostEnvironment(repo.env), NTS_TOOLING_SLICE: slice },
    owned: { ...ownMemory(join(repo.dir, "observations")), NTS_TOOLING_SLICE: slice } });
  const run = (commit: string, label: string, inverses: readonly (string | RevertRange)[] = [clean]) => {
    const result = gate.run(commit, ["gate-inputs", "tooling-types"], label, undefined, { censusReverts: inverses });
    const stepLog = join(result.run, "tooling-types.log"), runLog = join(result.run, "full-check.log");
    assert.ok(existsSync(stepLog), JSON.stringify(result) + (existsSync(runLog) ? "\n" + readFileSync(runLog, "utf8") : ""));
    const log = readFileSync(stepLog, "utf8");
    const policy = JSON.parse(readFileSync(inventoryPolicyPath(result.run), "utf8")) as InventoryPolicy;
    return { result, log, policy };
  };
  const passed = run(clean, "core");
  assert.deepEqual(passed.result.steps, { "gate-inputs": "PASS", "tooling-types": "PASS" }, passed.log);
  assert.deepEqual(passed.policy[INVENTORY_POLICY_STEPS], ["gate-inputs"]);
  assert.deepEqual(Object.keys(passed.policy.baseline), ["gate-inputs"]);
  assert.match(passed.log, /improved, record pending: tooling\/tsconfig\.json/);

  const bad = repo.commit({ [module]: 'export const value: number = "wrong";\n' }, "introduce a diagnostic");
  const failed = run(bad, "core-diagnostic");
  assert.deepEqual(failed.result.steps, { "gate-inputs": "PASS", "tooling-types": "FAIL" }, failed.log);
  assert.match(failed.log, /fixture-types\/subject\.ts: strict diagnostics rose from 0 to 1/);
  assert.match(failed.log, /fixture-types\/subject\.ts:1:\d+ TS2322/);

  const reader = "tooling/gate/landing-inventory-output.ts";
  const readerSource = replaceOnce(readFileSync(join(repo.root, reader), "utf8"),
    "export const INVENTORY_POLICY_STEPS =", "const INVENTORY_POLICY_STEPS =");
  const legacy = repo.commit({ [module]: "export const value = 1;\n", [reader]: replaceOnce(readerSource,
    "  const scope = policy[INVENTORY_POLICY_STEPS];\n  return scope === undefined || scope.includes(step) ? policy : undefined;", "  return policy;") },
  "historical reader without policy scopes");
  const replay = run(legacy, "core-probe");
  assert.deepEqual(replay.result.steps, { "gate-inputs": "PASS", "tooling-types": "PASS" }, replay.log);
  assert.equal(replay.policy.baseline["tooling-types"], record);

  repo.git(["switch", "-q", "--detach", clean]);
  const a = repo.commit({ "span.txt": "red\n" }, "A broke a wide-only check");
  const b = repo.commit({ "span.txt": "builds on A\n", "fixture-reader.txt": "declared\n" }, "B placed the existing fallback input");
  const git = new Git(repo.root, repo.env);
  const range = { parent: clean, tip: b };
  await t.test("a span restores the fallback allowance retired by its later member", () => {
    const span = composeReverts(git, b, [a], () => "take out the span", undefined, new Map([[a, { ...range, commits: [a, b] }]]));
    assert.ok("commit" in span);
    assert.deepEqual(span.inverses, [range]);
    const spanRun = run(span.commit, "core-after-span", span.inverses);
    assert.deepEqual(spanRun.result.steps, { "gate-inputs": "PASS", "tooling-types": "PASS" }, spanRun.log);
    assert.deepEqual(JSON.parse(spanRun.policy.baseline["gate-inputs"]!).files, [restored]);
  });
  await t.test("a single inverse restores the same allowance from its own endpoints", () => {
    const singleton = composeReverts(git, b, [b], () => "take out only B");
    assert.ok("commit" in singleton);
    assert.deepEqual(singleton.inverses, [{ parent: a, tip: b }]);
    const singleRun = run(singleton.commit, "core-after-single-revert", singleton.inverses);
    assert.deepEqual(singleRun.result.steps, { "gate-inputs": "PASS", "tooling-types": "PASS" }, singleRun.log);
  });
});
