import { startTestUnit, testUserManager } from "../gate/test-unit.ts";
import {fixtureEnvironment} from "../gate/test-environment.ts";
// node --test tooling/full-check/count.test.ts
//
// The count step over a fixture plan.md, fixture branches and pull requests,
// fixture worktrees and a fixture ~/.cache, and its keep list against this
// tree: every tool it names still writes the folder it keeps.
import assert from "node:assert/strict";
import { chmodSync, existsSync, lstatSync, lutimesSync, mkdirSync, mkdtempSync, renameSync, rmSync, symlinkSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import {fileURLToPath} from 'node:url';
import { test, type TestContext } from "node:test";
import {CARGO_PROFILE_LOCKS,retainIncremental} from '../gate/incremental-retention.ts';
import { count, countSurvey, declaredTargets, targetInventory, poolWorktree, populated, parseWorktrees, planNames, readKeep, stopSlices, sweep, writerNames, type CountInput, type Keep, type Slice } from "./count.ts";
import {declaredRunRoots,scratchRecordCitations} from './keep.ts';
import {costLedger} from './cost-retention.ts';
import { spawnTest, waitFor } from "../gate/test-wait.ts";
import {gitArguments} from "../gate/git-arguments/main.ts";
import {copyModuleClosure} from "../gate/module-closure-fixture.ts";
import {generatedJavaScript} from "../gate/generated-javascript.ts";
import { removeTestScratch, testScratch } from "../gate/test-scratch.ts";
import { removable as makeRemovable } from "../gate/removable-tree.ts";
import { settled, UnreadableEntry } from "./settled.ts";
import { bindsToProperties } from "../gate/scopes/bound-slice.ts";
import { createHash, randomUUID } from "node:crypto";
import { readFileSync } from "node:fs";
import { OWNER_MARK } from "../conformance/node-environment.ts";
import {reuse} from '../conformance/pin.ts';
import {citationIndexPass,fileMentions,liveAgentPins,liveUses,type AgentPinObservations} from './agent-pins.ts';
import {readOpenIssueTexts,type OpenIssueText} from './open-issues.ts';

import {CgroupObservations,CgroupDeparted,HostObservationError,diskMount,hostObservations,type CgroupFiles} from '../gate/host-observations.ts';
import {DiskCapacity} from '../gate/disk-capacity.ts';
import {ownMemory} from '../gate/test-memory.ts';
import {describeFullCheckDiskWait,measureDiskCensus,observedDiskWait,readDiskCensus,type DiskCensus,type ReportedDiskWait} from './disk-census.ts';
import {DEBUG_PROFILE_REASON,DISK_TRASH} from '../gate/disk-reclamation.ts';
import {workerPresenceFile,writeWorkerPresence} from '../landing/pool-presence.ts';
import {completeBuild} from '../gate/build-completion.ts';
import {landingLayout} from '../landing/layout.ts';
import {layout as fullCheckLayout} from './layout.ts';
import {GateResource} from '../gate/gate-resource.ts';
import {scratchRepo} from '../landing/scratch-repo.ts';
import {prepareMeasurementCode} from './controller.ts';

const NOW = Date.parse("2026-11-06T12:00:00Z");
const CLOCK = { wallNow: () => NOW };
const DAY = 86_400_000;
const MAIN = "a".repeat(40), VERIFIED = "b".repeat(40), OTHER = "c".repeat(40);

const PLAN = `# The plan

## Now
- Landing next: pending records (\`coordinator/pending-records\`).
- The shared TypeScript oracle (#193, \`node/oracle-e039\`). The other \`node/*\`
  branches are its earlier rounds, deleted after.
- Memory: stage 3 comes from \`refs/cited/252b3ba25611\`; its fixture on
  \`refs/heads/helper4/lifetime-field-overwrite-finding\`.
- The asynchronous benchmark harness (#56), then the parked JetStream pull
  requests #69 to #74; #118 after its licence check.
- A commit #3e8c1cab3 is not a pull request, and \`not a branch\` is prose.
- Chromium, paused, keeps its tree \`~/Projects/nts-lanes/chromium/\`.
`;

/** A keep list like keep.json's, over fixture writers. */
const KEEP: Record<string, Keep> = {
  "nts-pool": { kind: "pool", why: "the pool" },
  "nts-landing": { kind: "runs", who: "the landing check", why: "the landing check's" },
  "nts-full-check": { kind: "runs", who: "the full check", why: "the full check's" },
  "nts-pins": { kind: "pins", why: "pins" },
  "nts-chromium-checkpoint1": { kind: "kept", why: "slow to rebuild" },
  "nts-chromium-checkpoint2": { kind: "kept", why: "slow to rebuild" },
  "nts": { kind: "folders", why: "the tools' caches", folders: {
    "apple": { kind: "kept", writer: "tooling/apple.sh", why: "libuv" },
    "node-deps": { kind: "kept", writer: "tooling/deps.mjs", why: "archives" },
    "outcomes": { kind: "scratch", writer: "tooling/outcomes.ts" },
  } },
  "nts-gate": { kind: "folders", why: "the gate's", folders: {
    "bin": { kind: "kept", writer: "tooling/run.mjs", why: "binaries" },
    "runs": { kind: "logs", who: "gates run by hand", writer: "tooling/run.mjs", why: "their logs" },
    "tree": { kind: "kept", writer: "tooling/pinned.sh", why: "pinned.sh's tree" },
  } },
  "nts-messages": { kind: "scratch", writer: "tooling/messages.ts" },
  "nts-jvm-verifies": { kind: "scratch", writer: "tooling/verifies.ts", days: 7 },
  "nts-gone-tool": { kind: "kept", writer: "tooling/gone.ts", why: "a tool since deleted" },
};

function rootFixture(t: TestContext): string {
  const root = mkdtempSync(join(tmpdir(), "full-check-root-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  mkdirSync(join(root, "tooling"));
  writeFileSync(join(root, "tooling/apple.sh"), 'root="${NTS_APPLE_ROOT:-$HOME/.cache/nts/apple}"\n');
  writeFileSync(join(root, "tooling/deps.mjs"), "cache: join(homedir(), '.cache', 'nts', 'x'), join(home, \".cache\", \"nts\", \"node-deps\")\n");
  writeFileSync(join(root, "tooling/outcomes.ts"), 'const SCRATCH = join(homedir(), ".cache/nts/outcomes", String(process.pid));\n');
  writeFileSync(join(root, "tooling/run.mjs"), 'const PIN_ROOT = join(cache, "nts-gate", "bin");\nconst RUN_DIR = join(homedir(), ".cache/nts-gate/runs", stamp);\n');
  writeFileSync(join(root, "tooling/pinned.sh"), 'tree=${NTS_GATE_TREE:-$HOME/.cache/nts-gate/tree}\n');
  writeFileSync(join(root, "tooling/messages.ts"), 'const base = join(homedir(), ".cache/nts-messages");\n');
  writeFileSync(join(root, "tooling/verifies.ts"), 'const base = join(homedir(), ".cache/nts-jvm-verifies");\n');
  return root;
}

function cacheFixture(t: TestContext): string {
  const cache = mkdtempSync(join(tmpdir(), "full-check-cache-"));
  t.after(() => removeTestScratch(cache));
  const folder = (path: string, ageDays = 0) => {
    const full = join(cache, path);
    mkdirSync(full, { recursive: true });
    const when = new Date(NOW - ageDays * DAY);
    utimesSync(full, when, when);
  };
  for (const path of ["nts-pool/1", "nts-pool/2", "nts-landing/tree", "nts-landing/target", "nts-landing/runs/today",
    "nts-full-check/tree", "nts-full-check/runs/yesterday", "nts-pins/tree", "nts-pins/target", `nts-pins/${MAIN.slice(0, 12)}`,
    `nts-pins/${VERIFIED.slice(0, 12)}`, "nts-chromium-checkpoint1", "nts-chromium-checkpoint2", "nts/apple", "nts/node-deps",
    "nts-gate/bin", "nts-messages/run-now", "not-nts-at-all", "ntsc-is-not-nts"]) folder(path);
  folder("nts-landing/runs/last-week", 7);
  folder("nts-full-check/runs/four-days", 4);
  folder("nts-gate/runs/today");
  folder("nts-gate/runs/latest", 9); // the link to the newest run, whatever its age
  folder("nts-gate/runs/last-week", 7);
  folder("nts-messages/run-stopped", 2);
  folder("nts-jvm-verifies/failed-kept-a-week", 3);
  folder("nts-jvm-verifies/failed-past-its-week", 8);
  folder("nts/outcomes/12345", 9);
  folder(`nts-pins/${OTHER.slice(0, 12)}`);
  folder("nts-pool/scratch");
  folder("nts-pool/"+DISK_TRASH);
  writeWorkerPresence(join(cache,'nts-pool/1'),'compiler/a-task','attached',NOW);
  folder("nts-gate/tree");
  folder("nts/snapshots");
  folder("nts-tsrs2-review-r1");
  folder("nts-gone-tool");
  // node-environment.ts's NODE_TEST_DIR roots: two left, one fresh, and other tools' folders.
  folder("n1a6c", 2);
  folder("n26d/.tmp.2993385");
  folder("n26d", 3);
  folder("n2zz");
  folder("nvim");
  writeFileSync(join(cache, "nvim/init.lua"), "-- a tool's own\n");
  folder("node", 9);
  writeFileSync(join(cache, "node/compile-cache"), "");
  folder("node", 9);
  writeFileSync(join(cache, "nts-land.lock"), ""); // a file, not a folder
  return cache;
}

function input(t: TestContext, overrides: Partial<CountInput> = {}): CountInput {
  const cache = overrides.cache ?? cacheFixture(t);
  return {
    plan: PLAN,
    local: ["main", "verified", "coordinator/pending-records", "node/oracle-e039", "node/oracle-pre-fold", "helper4/lifetime-field-overwrite-finding", "chatgpt/forgotten", "512-an-open-task", "513-a-closed-task"],
    remote: ["main", "verified", "chatgpt/jetstream-acorn", "chatgpt/octane-crypto", "chatgpt/closed-one", "coordinator/pending-records", "chatgpt/stack-base", "chatgpt/unnamed-base"],
    pulls: [
      { number: 70, headRefName: "chatgpt/jetstream-acorn", isCrossRepository: false },
      { number: 315, headRefName: "chatgpt/octane-crypto", isCrossRepository: false },
      { number: 71, headRefName: "chatgpt/closed-one", isCrossRepository: true },
      { number: 72, headRefName: "chatgpt/stacked-port", baseRefName: "chatgpt/stack-base", isCrossRepository: false },
      { number: 316, headRefName: "chatgpt/also-stacked", baseRefName: "chatgpt/unnamed-base", isCrossRepository: false },
    ],
    issues: [512],
    worktrees: [
      { path: "/home/u/Projects/nts", branch: "refs/heads/main" },
      { path: join(cache, "nts-pool/1"), branch: "refs/heads/compiler/a-task" },
      { path: join(cache, "nts-landing/tree"), head: MAIN },
      { path: join(cache, "nts-full-check/tree"), head: MAIN },
      { path: join(cache, "nts-full-check/controller"), head: VERIFIED },
      { path: join(cache, "nts-pins/tree"), head: MAIN },
      { path: join(cache, "nts-gate/tree"), head: OTHER },
      { path: "/home/u/Projects/nts-lanes/node", branch: "refs/heads/node/oracle-e039" },
      { path: join(dirname(cache), "Projects/nts-lanes/chromium"), branch: "refs/heads/chromium/counter-tree-profile" },
      { path: join(cache, "nts-scratch/review"), head: OTHER },
      { path: join(cache, "nts-pool/1/nested"), head: OTHER },
      { path: "/gone/worktree", head: OTHER, prunable: true },
    ],
    shared: "/home/u/Projects/nts",
    cache,
    root: overrides.root ?? rootFixture(t),
    main: MAIN,
    verified: VERIFIED,
    // Slices within the rules: a run's populated aggregate, its empty
    // worker bound to it, the hierarchy's structural parents, and another
    // tool's slice.
    slices: [
      { unit: "ntscensusrunp1xaaaa.slice", active: true, populated: true, bindsTo: ["run-step.scope"], ageMs: 7_200_000 },
      { unit: "ntscensusrunp1xaaaa-w0.slice", active: true, populated: false, bindsTo: ["ntscensusrunp1xaaaa.slice"], ageMs: 7_200_000 },
      { unit: "nts.slice", active: true, populated: false, bindsTo: [], ageMs: 7_200_000 },
      { unit: "app-example.slice", active: true, populated: false, bindsTo: [], ageMs: 7_200_000 },
    ],
    activeUnits: ["run-step.scope", "ntscensusrunp1xaaaa.slice", "ntscensusrunp1xaaaa-w0.slice", "nts.slice", "app-example.slice"],
    now: NOW,
    ...overrides,
  };
}

test("plan.md names branches in backticks, prefix globs and pull request numbers", () => {
  const named = planNames(PLAN);
  assert.ok(named.names.has("coordinator/pending-records"));
  assert.ok(named.names.has("helper4/lifetime-field-overwrite-finding"), "a refs/heads/ spelling names the branch");
  assert.deepEqual(named.prefixes, ["node/"]);
  assert.ok(!named.names.has("not a branch"));
  assert.deepEqual([...named.paths], ["~/Projects/nts-lanes/chromium"], "a path, not a branch, without its trailing slash");
  assert.deepEqual([...named.pulls].sort((a, b) => a - b), [56, 69, 70, 71, 72, 73, 74, 118, 193]);
});

test("the count names the live measurement source slot and Git reuses it after its unit exits", t => {
  const repo = scratchRepo(t, "measurement-code-slot"), cache = cacheFixture(t), paths = fullCheckLayout(cache);
  const first = repo.git(["rev-parse", "HEAD"]);
  const second = repo.commit({"README.md": "after handoff"}, "later accepted code");
  repo.git(["worktree", "add", "--detach", paths.controllerRun, second]);
  prepareMeasurementCode(repo.root, paths.measurementCode, first, repo.env);
  const tree = paths.measurementCode, stale = join(tree, "interrupted.tmp");
  writeFileSync(stale, "left by the old unit");
  const observed = input(t, {cache, worktrees: parseWorktrees(repo.git(["worktree", "list", "--porcelain"]))});
  const live = GateResource.tryAcquire(`${tree}.lock`);
  assert.ok(live);
  try {
    const counted = count({...observed, measurementUnit: true}, KEEP);
    assert.ok(counted.notices?.some(line => line.includes(tree) && line.includes("held by nts-full-check-gate")));
    assert.ok(counted.red.every(line => !line.includes(tree) && !line.includes(paths.controllerRun)));
    assert.throws(() => prepareMeasurementCode(repo.root, tree, second, repo.env), /measurement code tree is in use/);
    assert.equal(repo.git(["rev-parse", "HEAD"], tree), first);
  } finally { live.close(); }
  const released = count({...observed, measurementUnit: false}, KEEP);
  assert.ok(released.notices?.some(line => line.includes(tree) && line.includes("available for the next measurement")));
  assert.ok(released.removable.every(row => row.path !== tree));
  prepareMeasurementCode(repo.root, tree, second, repo.env);
  assert.equal(repo.git(["rev-parse", "HEAD"], tree), second);
  assert.equal(existsSync(stale), false);
  assert.equal(existsSync(join(tree, "target")), false);
  assert.equal(parseWorktrees(repo.git(["worktree", "list", "--porcelain"])).filter(row => row.path === tree).length, 1);
});

test("the count names every branch, worktree and cache folder outside its rules, and why", t => {
  const result = count(input(t), KEEP);
  assert.equal(result.verdict, "FAIL");
  const red = result.red;
  const has = (pattern: RegExp) => assert.ok(red.some(line => pattern.test(line)), `${pattern}\n${red.join("\n")}`);
  const lacks = (pattern: RegExp) => assert.ok(!red.some(line => pattern.test(line)), `${pattern}\n${red.join("\n")}`);

  // Branches.
  has(/^branch chatgpt\/forgotten \(on the machine\): named by no open issue and not in docs\/plan\.md$/);
  has(/^branch chatgpt\/octane-crypto \(on GitHub\): .*open pull request #315, which docs\/plan\.md does not name/);
  has(/^branch chatgpt\/closed-one \(on GitHub\)/); // the head of a fork's pull request names nothing here
  lacks(/branch (main|verified) /);
  lacks(/^branch coordinator\/pending-records/);
  lacks(/^branch node\/oracle-(e039|pre-fold)/); // named, and covered by `node/*`
  lacks(/^branch helper4\//);
  lacks(/^branch chatgpt\/jetstream-acorn/); // the head of open #70, inside "#69 to #74"
  lacks(/^branch chatgpt\/stack-base/); // the base of open #72, which the plan names: deleting it would close #72
  has(/^branch chatgpt\/unnamed-base \(on GitHub\): named by no open issue and not in docs\/plan\.md$/); // the base of #316, which the plan does not name
  lacks(/^branch 512-an-open-task/); // a task's branch, its issue open
  has(/^branch 513-a-closed-task \(on the machine\): named by no open issue and not in docs\/plan\.md$/); // its issue is not open

  // Worktrees.
  has(/^worktree \/home\/u\/Projects\/nts-lanes\/node \(node\/oracle-e039\): outside the pool \(~\/\.cache\/nts-pool\/<n>\), and docs\/plan\.md does not name it$/);
  lacks(/^worktree \S*nts-lanes\/chromium /); // named by the plan, kept with its paused task
  has(/^worktree .*nts-scratch\/review \(detached at cccccccccccc\): outside the pool/);
  has(/^worktree .*nts-pool\/1\/nested .*outside the pool/);
  has(/^worktree \/gone\/worktree .*its folder is gone/);
  for (const kept of ["/home/u/Projects/nts ", "nts-pool/1 ", "nts-landing/tree", "nts-full-check/tree", "nts-full-check/controller", "nts-pins/tree", "nts-gate/tree"]) lacks(new RegExp(`^worktree \\S*${kept.replaceAll("/", "\\/")}`));

  // Cache folders.
  has(/^~\/\.cache\/nts-tsrs2-review-r1: an nts folder no rule keeps$/);
  has(/^~\/\.cache\/nts-landing\/runs: 1 folder\(s\), 7\.0 days old \(last-week\) of the landing check; logs are kept three days$/);
  has(/^~\/\.cache\/nts-full-check\/runs: 1 folder\(s\), 4\.0 days old \(four-days\) of the full check/);
  has(new RegExp(`^~/\\.cache/nts-pins/${OTHER.slice(0, 12)}: a pin main does not use`));
  has(/^~\/\.cache\/nts-pool\/scratch: not a pool slot/);
  lacks(new RegExp(DISK_TRASH.replaceAll('.','\\.')));
  has(/^~\/\.cache\/nts-gate\/runs: 1 folder\(s\), 7\.0 days old \(last-week\) of gates run by hand; logs are kept three days$/);
  lacks(/nts-gate\/(tree|runs\/(today|latest))/);
  has(/^~\/\.cache\/nts\/snapshots: kept by no entry of keep\.json under nts\/$/);
  has(/^~\/\.cache\/nts\/outcomes: 1 folder\(s\), 9\.0 days old \(12345\) left by tooling\/outcomes\.ts; a run removes its own folder$/);
  has(/^~\/\.cache\/nts-messages: 1 folder\(s\), 2\.0 days old \(run-stopped\) left by tooling\/messages\.ts/);
  has(/^~\/\.cache\/nts-gone-tool: keep\.json keeps it for tooling\/gone\.ts, which no longer writes it; take the entry out$/);
  lacks(/nts-messages\/run-now/);
  has(/^~\/\.cache\/nts-jvm-verifies: 1 folder\(s\), 8\.0 days old \(failed-past-its-week\) left by tooling\/verifies\.ts/);
  lacks(/runs\/(today|yesterday)/);
  lacks(/not-nts-at-all|ntsc-is-not-nts|nts-land\.lock/);
  lacks(/nts-chromium-checkpoint|nts\/apple|nts\/node-deps|nts-gate\/bin/);
  has(/^~\/\.cache\/n<pid>: 2 folder\(s\), 2\.0 to 3\.0 days old \(n1a6c, n26d\), NODE_TEST_DIR roots left by tooling\/conformance\/node-environment\.ts; a runner removes its own$/);
  lacks(/^~\/\.cache\/(?:n2zz|nvim|node)\b/); // fresh, or another tool's
  lacks(new RegExp(`nts-pins/(${MAIN.slice(0, 12)}|${VERIFIED.slice(0, 12)}|tree|target)`));
  assert.equal(red.length, 21, red.join("\n"));
});

test("each run root's raw-cost lock and ledger beside it are the collector's own, never a leftover", t => {
  const cache = mkdtempSync(join(tmpdir(), "full-check-cache-"));
  t.after(() => rmSync(cache, { recursive: true, force: true }));
  mkdirSync(join(cache, "nts-pool/1"), { recursive: true });
  const keep: Record<string, Keep> = { ...KEEP, "nts-gate": { kind: "folders", why: "the gate's", folders: {
    "runs": { kind: "logs", gateRunRoot: true, who: "gates run by hand", writer: "tooling/run.mjs", why: "their logs" } } } };
  const roots = declaredRunRoots(cache, keep);
  assert.deepEqual(roots.map(root => root.slice(cache.length + 1)).sort(), ["nts-full-check/runs", "nts-gate/runs", "nts-landing/runs"]);
  for (const root of roots) {
    mkdirSync(join(root, "today"), { recursive: true });
    writeFileSync(root + ".cost-retention.lock", "");
    writeFileSync(costLedger(root), JSON.stringify({ version: 1, rows: {} }));
  }
  const clean: Partial<CountInput> = {
    cache, local: ["main"], remote: ["main", "verified"], pulls: [],
    worktrees: [{ path: "/home/u/Projects/nts", branch: "refs/heads/main" }, { path: join(cache, "nts-pool/1"), head: MAIN }],
  };
  assert.deepEqual(count(input(t, clean), keep), { verdict: "PASS", red: [], notes: [], removable: [], stoppable: [] });
});

test("a machine within the rules is green; one the count could not read is not", t => {
  const cache = mkdtempSync(join(tmpdir(), "full-check-cache-"));
  t.after(() => rmSync(cache, { recursive: true, force: true }));
  mkdirSync(join(cache, "nts-pool/1"), { recursive: true });
  const clean: Partial<CountInput> = {
    cache, local: ["main", "coordinator/pending-records"], remote: ["main", "verified"], pulls: [],
    worktrees: [{ path: "/home/u/Projects/nts", branch: "refs/heads/main" }, { path: join(cache, "nts-pool/1"), head: MAIN }],
  };
  assert.deepEqual(count(input(t, clean), KEEP), { verdict: "PASS", red: [], notes: [], removable: [], stoppable: [] });
  const blind = count(input(t, { ...clean, remote: { error: "network unreachable" }, pulls: { error: "gh: not logged in" }, issues: { error: "gh: not logged in" } }), KEEP);
  assert.equal(blind.verdict, "INSTRUMENT");
  assert.deepEqual(blind.notes, [
    "not counted: GitHub's branches (network unreachable)",
    "not counted: GitHub's open pull requests (gh: not logged in), so no branch is named by one",
    "not counted: GitHub's open issues (gh: not logged in), so no branch is named by one",
  ]);
});

test("a historical gate's pin directory is a report-only leftover", t => {
  const cache = testScratch(t, "count-historical-pin");
  const gate = join(cache, "nts-gate");
  mkdirSync(gate);
  const facts = input(t, {
    cache, root: cache, local: [], remote: [], pulls: [], issues: [], worktrees: [], slices: [],
  });
  assert.equal(count(facts).verdict, "PASS");

  const pin = join(gate, "bin", "a".repeat(64));
  mkdirSync(pin, { recursive: true });
  const compiler = join(pin, "nts");
  writeFileSync(compiler, "historical compiler");
  const result = count(facts);
  assert.equal(result.verdict, "FAIL");
  assert.deepEqual(result.red, ["~/.cache/nts-gate/bin: kept by no entry of keep.json under nts-gate/"]);
  assert.deepEqual(result.removable, []);
  assert.equal(readFileSync(compiler, "utf8"), "historical compiler");
});

test('the count names corrupt and future worker records, and leaves the normal missing default quiet',t=>{
  const cache=cacheFixture(t),tree=join(cache,'nts-pool/1'),file=workerPresenceFile(tree);
  for(const body of [null,'{broken',JSON.stringify({version:99})]){
    if(body===null)rmSync(file);else writeFileSync(file,body);
    const result=count(input(t,{cache}),KEEP);
    assert.equal(result.red.some(line=>line.includes(file)&&line.includes('kept as attached')),body!==null,result.red.join('\n'));
    if(body===null)assert.equal(existsSync(file),false);else assert.equal(readFileSync(file,'utf8'),body);
  }
});

test('the count explains a branch changed without presence publication',t=>{
  const cache=cacheFixture(t),tree=join(cache,'nts-pool/1'),file=workerPresenceFile(tree);
  writeWorkerPresence(tree,'compiler/a-task','detached',NOW);
  const bytes=readFileSync(file,'utf8'),detached=count(input(t,{cache}),KEEP);
  assert.ok(!detached.red.some(line=>line.includes(tree)&&line.includes('presence')),detached.red.join('\n'));
  const switched=count(input(t,{cache,worktrees:[{path:tree,branch:'refs/heads/compiler/new-task'}]}),KEEP);
  assert.ok(switched.red.some(line=>line.includes('kept as attached')&&line.includes('branch changed without presence publication: record names compiler/a-task, tree holds compiler/new-task')),switched.red.join('\n'));
  assert.equal(readFileSync(file,'utf8'),bytes,'count never repairs a mismatched presence');
});

test('presence diagnostics follow canonical pool membership through a cache alias',t=>{
  const cache=cacheFixture(t),tree=join(cache,'nts-pool/1'),file=workerPresenceFile(tree),alias=cache+'-alias';
  symlinkSync(cache,alias);t.after(()=>rmSync(alias));writeFileSync(file,'{broken');
  for(const path of [tree,join(alias,'nts-pool/1')]){
    const result=count(input(t,{cache:alias,worktrees:[{path,branch:'refs/heads/compiler/a-task'}]}),KEEP);
    assert.ok(result.red.some(line=>line.includes(file)&&line.includes('kept as attached')),result.red.join('\n'));
  }
});

test("a listed cache child that disappears before stat leaves the other count lines intact", t => {
  const cache = mkdtempSync(join(tmpdir(), "full-check-vanished-"));
  t.after(() => rmSync(cache, { recursive: true, force: true }));
  const gone = join(cache, "nts-gone"), kept = join(cache, "nts-still-here");
  mkdirSync(gone); mkdirSync(kept);
  let removed = false;
  const folderStat = (path: string) => {
    if (path === gone) { rmSync(path, { recursive: true }); removed = true; }
    return lstatSync(path);
  };
  const result = count(input(t, { cache, local: ["main"], remote: ["main"], pulls: [], issues: [], worktrees: [], folderStat }), {});
  assert.equal(removed, true, "the supplied stat must run after the real listing");
  assert.equal(result.verdict, "FAIL");
  assert.deepEqual(result.red, ["~/.cache/nts-still-here: an nts folder no rule keeps"]);
  assert.deepEqual(result.notes, []);
});

test("listed cache stat errors other than disappearance retain their named failure", t => {
  const cache = mkdtempSync(join(tmpdir(), "full-check-unreadable-"));
  t.after(() => rmSync(cache, { recursive: true, force: true }));
  const path = join(cache, "nts-unreadable"); mkdirSync(path);
  for (const code of ["EACCES", "EIO"]) {
    const failure = Object.assign(new Error(code + ": lstat " + path), { code, path });
    const folderStat = (candidate: string) => { if (candidate === path) throw failure; return lstatSync(candidate); };
    assert.throws(() => count(input(t, { cache, folderStat }), {}), error => error === failure);
  }
});

test("a listed node test root that disappears before its contents are read is absent", t => {
  const cache = mkdtempSync(join(tmpdir(), "full-check-vanished-node-root-"));
  t.after(() => rmSync(cache, { recursive: true, force: true }));
  const root = join(cache, "n12345"); mkdirSync(root);
  writeFileSync(join(root, OWNER_MARK), "0\n");
  utimesSync(root, new Date(NOW - 2 * DAY), new Date(NOW - 2 * DAY));
  let observed = 0;
  const folderStat = (path: string) => {
    const info = lstatSync(path);
    // cacheLines lists first; nodeTestRoots then takes its own real listing.
    if (path === root && ++observed === 2) rmSync(root, { recursive: true });
    return info;
  };
  const result = count(input(t, { cache, local: ["main"], remote: ["main"], pulls: [], issues: [], worktrees: [], folderStat }), {});
  assert.equal(observed, 2, "removal follows nodeTestRoots's real listing and stat");
  assert.deepEqual(result, { verdict: "PASS", red: [], notes: [], removable: [], stoppable: [] });
});

test("the count names an empty nts slice bound to no active unit, and only that", t => {
  const cache = mkdtempSync(join(tmpdir(), "full-check-cache-"));
  t.after(() => rmSync(cache, { recursive: true, force: true }));
  mkdirSync(join(cache, "nts-pool/1"), { recursive: true });
  const clean: Partial<CountInput> = {
    cache, local: ["main", "coordinator/pending-records"], remote: ["main", "verified"], pulls: [],
    worktrees: [{ path: "/home/u/Projects/nts", branch: "refs/heads/main" }],
  };
  const left: Slice = { unit: "ntscensusleftp2xbbbb.slice", active: true, populated: false, bindsTo: [], ageMs: 7_200_000 };
  const judged = (slices: Slice[], activeUnits: string[] = []) => count(input(t, { ...clean, slices, activeUnits }), KEEP);
  const lines = (result: ReturnType<typeof count>) => result.red.filter(line => line.startsWith("slice "));

  const unbound = judged([left]);
  assert.deepEqual(lines(unbound), [`slice ${left.unit}: empty and bound to no active unit; the run that started it is gone`]);
  assert.deepEqual(unbound.stoppable, [{ unit: left.unit, why: "empty and bound to no active unit" }]);

  // Bound to a unit that is no longer active: as unbound.
  assert.deepEqual(lines(judged([{ ...left, bindsTo: ["gone.scope"] }], [])), lines(unbound));
  // Younger than the count's own hour, or its age unread: a run on older
  // code may still start in it; a note, never a stop.
  const young = judged([{ ...left, ageMs: 5 * 60_000 }]);
  assert.deepEqual(lines(young), []);
  assert.deepEqual(young.stoppable, []);
  assert.deepEqual(young.notes, [`slice ${left.unit}: empty and bound to no active unit, but only 5 min old; a run may still start in it`]);
  const unreadAge = judged([{ ...left, ageMs: null }]);
  assert.deepEqual(lines(unreadAge), []);
  assert.deepEqual(unreadAge.notes, [`slice ${left.unit}: empty and bound to no active unit, its age unread; kept until a count can prove it old`]);
  // Bound to a live unit: it stops with that unit, not the sweep's.
  assert.deepEqual(lines(judged([{ ...left, bindsTo: ["live.scope"] }], ["live.scope"])), []);
  // Populated, inactive, lasting (nts.slice, a rank's) and another tool's: not a leftover.
  assert.deepEqual(lines(judged([{ ...left, populated: true }])), []);
  assert.deepEqual(lines(judged([{ ...left, active: false }])), []);
  assert.deepEqual(lines(judged([{ ...left, unit: "nts.slice" }])), []);
  assert.deepEqual(lines(judged([{ ...left, unit: "nts-ragentjob.slice" }])), []);
  // An ancestor systemd created implicitly, bound to nothing (#1369): a leftover like any other.
  assert.deepEqual(lines(judged([{ ...left, unit: "nts-ragentjob-r0123abcd.slice" }])),
    ["slice nts-ragentjob-r0123abcd.slice: empty and bound to no active unit; the run that started it is gone"]);
  assert.deepEqual(lines(judged([{ ...left, unit: "app-example.slice" }])), []);

  const blind = judged([], []);
  assert.equal(blind.verdict, "PASS");
  const unread = count(input(t, { ...clean, slices: { error: "no user bus" } }), KEEP);
  assert.equal(unread.verdict, "INSTRUMENT");
  assert.deepEqual(unread.notes, ["not counted: the user manager's slices (no user bus)"]);
});

test("the sweep stops an empty unbound slice by name, and keeps a populated one and one bound to a live unit", async t => {
  const id = randomUUID().slice(0, 8);
  const empty = `ntscount${id}empty.slice`, held = `ntscount${id}held.slice`, bound = `ntscount${id}bound.slice`, scope = `ntscount${id}.scope`;
  const ctl = (...args: string[]) => testUserManager("systemctl", [...args]);
  const stop = (unit: string) => { try { ctl("stop", unit); } catch { /* already gone */ } };
  t.after(() => { stop(scope); stop(bound); stop(held); stop(empty); });
  const startSlice = (unit: string, bindsTo?: string) => {
    const binds = bindsToProperties(bindsTo);
    const started = testUserManager("busctl", ["call", "org.freedesktop.systemd1", "/org/freedesktop/systemd1", "org.freedesktop.systemd1.Manager",
      "StartTransientUnit", "ssa(sv)a(sa(sv))", unit, "fail", String(3 + binds.length / 4),
      "Description", "s", "nts count sweep test", "StopWhenUnneeded", "b", "false", "CollectMode", "s", "inactive-or-failed", ...binds, "0"], { once: true });
    assert.equal(started.status, 0, started.stderr);
    assert.equal(ctl("start", unit).status, 0);
  };
  startSlice(empty);
  startSlice(held);
  const sleeper=startTestUnit(["--scope","--collect","--quiet",`--unit=${scope}`,`--slice=${held}`,"sleep","60"],{env:fixtureEnvironment(t)});
  t.after(async()=>{ctl("stop",scope);await sleeper.ended;});
  const group = ctl("show", held, "--property=ControlGroup", "--value").stdout.trim();
  await waitFor("the held slice populated by its scope", () => /^populated 1$/m.test(readFileSync(`/sys/fs/cgroup${group}/cgroup.events`, "utf8")),{stopped:sleeper.stopped});
  startSlice(bound, scope);

  const why = "empty and bound to no active unit";
  const lines = stopSlices([{ unit: empty, why }, { unit: held, why }, { unit: bound, why }]);
  assert.deepEqual(lines, [
    `stopped ${empty}: ${why}`,
    `kept ${held}: holds a process again`,
    `kept ${bound}: bound to ${scope}, which is active`,
  ]);
  // Unloaded reads from the unit list, not `show`: showing a collected
  // slice loads it again by name to answer.
  const listed = () => (JSON.parse(ctl("list-units", "--all", "--type=slice", "--output=json").stdout) as { unit: string }[]).map(u => u.unit);
  await waitFor("the stopped slice unloaded", () => !listed().includes(empty));
  assert.ok(listed().includes(held));
  assert.ok(listed().includes(bound));
});

test("git's worktree listing is read with its detached, branch and prunable entries", () => {
  const porcelain = "worktree /a\nHEAD 1111\nbranch refs/heads/main\n\nworktree /b\nHEAD 2222\ndetached\n\nworktree /c\nHEAD 3333\ndetached\nprunable gitdir file points to non-existent location\n\n";
  assert.deepEqual(parseWorktrees(porcelain), [
    { path: "/a", head: "1111", branch: "refs/heads/main" },
    { path: "/b", head: "2222" },
    { path: "/c", head: "3333", prunable: true },
  ]);
});

test("keep.json is well formed, and a writer is matched by any of the ways the tools spell a folder", t => {
  const keep = readKeep();
  for (const name of ["nts-pool", "nts-landing", "nts-full-check", "nts-pins", "nts-chromium-checkpoint1", "nts-chromium-checkpoint2"]) assert.ok(keep[name], name);
  const root = rootFixture(t);
  assert.ok(writerNames(root, "tooling/apple.sh", "nts/apple"));
  assert.ok(writerNames(root, "tooling/deps.mjs", "nts/node-deps"));
  assert.ok(writerNames(root, "tooling/run.mjs", "nts-gate/bin"));
  assert.ok(!writerNames(root, "tooling/run.mjs", "nts-gate/tree"));
  assert.ok(!writerNames(root, "tooling/gone.ts", "nts-gone-tool"));
  const bad = join(root, "bad.json");
  writeFileSync(bad, JSON.stringify({ "nts-x": { kind: "scratch" } }));
  assert.throws(() => readKeep(bad), /names no writer/);
  writeFileSync(bad, JSON.stringify({ "nts-x": { kind: "folders", why: "w", folders: { y: { kind: "tidy", why: "z" } } } }));
  assert.throws(() => readKeep(bad), /nts-x\/y has an unknown kind tidy/);
  writeFileSync(bad, JSON.stringify({"nts-scratch":{kind:'issue-scratch',why:'issues',folders:{'788':{kind:'kept',why:'task'}}}}));
  assert.throws(()=>readKeep(bad),/nts-scratch\/788 is kept by issue state or committed record citation/);
});

test('record citation paths retain exact issue boundaries and both issue folder layouts',()=>{
  const cache='/home/owner/.cache';
  const text=['nts-scratch/12/raw.json','nts-scratch/120/raw.json',cache+'/nts-scratch/13`','~/.cache/nts-scratch/14)',
    cache+'/nts-15-scratch`','nts-16-scratch/file','nts-scratch/17junk/file','nts-scratch/018/file','nts-scratch/19'].join('\n');
  assert.deepEqual(scratchRecordCitations(text,cache),['nts-15-scratch','nts-16-scratch','nts-scratch/12','nts-scratch/120','nts-scratch/13','nts-scratch/14']);
});

test('the live keeper rows name their current writers without per-issue scratch entries',()=>{
  const keep=readKeep(),root=fileURLToPath(new URL('../..',import.meta.url)),scratch=keep['nts-scratch'];
  assert.ok(scratch?.kind==='issue-scratch');assert.ok(Object.keys(scratch.folders).every(name=>!/^[0-9]+$/.test(name)));
  for(const name of ['nts-full-check','nts-pinned-inputs','nts-inner','nts-chromium-bus']){
    const row=keep[name];assert.ok(row&&'writer' in row&&row.writer,name);assert.ok(writerNames(root,row.writer,name),name+' writer must own its current path');
  }
});

test("the count lists the kinds of folder leftover the full check removes itself, and only those", t => {
  const cache = cacheFixture(t), at = (path: string, ageDays: number) => { const when = new Date(NOW - ageDays * DAY); utimesSync(join(cache, path), when, when); };
  const pin = (sha: string, by: string) => {
    mkdirSync(join(cache, "nts-pins", sha));
    writeFileSync(join(cache, "nts-pins", sha, "provenance.json"), JSON.stringify({ sha, built_by: by }));
    at(`nts-pins/${sha}`, 2);
  };
  pin("d".repeat(12), "full-check");     // the full check's, a day old, named by no task: removed
  pin("e".repeat(12), "pin.ts");         // an agent's: a peer's evidence, a line only
  pin("3e8c1cab3000", "full-check");     // named in plan.md: kept
  // A stopped run's folder past its age, but something inside it is newer: a run may still write it.
  mkdirSync(join(cache, "nts-messages/still-written"));
  writeFileSync(join(cache, "nts-messages/still-written/log"), "now\n");
  at("nts-messages/still-written", 2);
  // A hand-run gate's logs past three days, still written inside: kept. The
  // services' own old runs (nts-landing, nts-full-check) stay lines only.
  mkdirSync(join(cache, "nts-gate/runs/still-writing"));
  writeFileSync(join(cache, "nts-gate/runs/still-writing/gate.log"), "now\n");
  at("nts-gate/runs/still-writing", 4);
  const result = count(input(t, { cache, plan: PLAN.replace("#3e8c1cab3", "#3e8c1cab3 (`3e8c1cab3000`)") }), KEEP);
  assert.deepEqual(result.removable.map(one => one.path.slice(cache.length + 1)).sort(), [
    `nts-gate/runs/last-week`, `nts-jvm-verifies/failed-past-its-week`, `nts-messages/run-stopped`, `nts-pins/${"d".repeat(12)}`, `nts/outcomes/12345`]);
  assert.ok(result.red.some(line => line.includes(`nts-pins/${"e".repeat(12)}: a pin main does not use`)), "a peer's pin is still named");
  assert.ok(result.red.some(line => line.includes("nts-landing/runs: 1 folder(s)")), "a service's old run is still named");
  assert.match(result.removable.find(one => one.path.endsWith("run-stopped"))!.why, /^left by tooling\/messages\.ts 2\.0 days ago$/);
  assert.match(result.removable.find(one => one.path.endsWith("runs/last-week"))!.why, /^logs of gates run by hand, 7\.0 days old; logs are kept three days$/);
});

test("the pin a records unit records with is in use, whatever main and verified are: it is neither a line nor a leftover", t => {
  const cache = cacheFixture(t), sha = "d".repeat(12);
  mkdirSync(join(cache, "nts-pins", sha));
  writeFileSync(join(cache, "nts-pins", sha, "provenance.json"), JSON.stringify({ sha, built_by: "full-check" }));
  const when = new Date(NOW - 2 * DAY);
  utimesSync(join(cache, "nts-pins", sha), when, when);
  const named = (result: ReturnType<typeof count>) => [result.removable.some(one => one.path.endsWith(`nts-pins/${sha}`)), result.red.some(line => line.includes(`nts-pins/${sha}`))];
  assert.deepEqual(named(count(input(t, { cache }), KEEP)), [true, true], "a day old, neither main's nor verified's: the full check's own leftover");
  // Main and verified moved past the run while its records unit records with its pin, for hours.
  assert.deepEqual(named(count(input(t, { cache, held: [sha] }), KEEP)), [false, false]);
});

test("a name that is not UTF-8 is walked by its bytes: the sweep removes its folder, and a fresh one keeps its folder unsettled", t => {
  const cache = cacheFixture(t), raw = (dir: string) => Buffer.concat([Buffer.from(join(cache, dir, "bad-")), Buffer.from([0xff])]);
  mkdirSync(join(cache, "nts-messages/run-bytes/captured"), { recursive: true });
  writeFileSync(raw("nts-messages/run-bytes/captured"), "x");
  chmodSync(join(cache, "nts-messages/run-bytes/captured"), 0o500);
  assert.deepEqual(sweep([{ path: join(cache, "nts-messages/run-bytes"), why: "old" }], cache, CLOCK), ["swept ~/.cache/nts-messages/run-bytes: old"]);
  assert.equal(existsSync(join(cache, "nts-messages/run-bytes")), false);
  // A stopped run's folder past its age, whose only fresh file has such a name: a run may still write it.
  mkdirSync(join(cache, "nts-messages/still-written-bytes"));
  writeFileSync(raw("nts-messages/still-written-bytes"), "now\n");
  const when = new Date(NOW - 2 * DAY);
  utimesSync(join(cache, "nts-messages/still-written-bytes"), when, when);
  const result = count(input(t, { cache }), KEEP);
  assert.ok(!result.removable.some(one => one.path.endsWith("still-written-bytes")), "a fresh file under a raw name is seen");
});

test("a stopped run's link to a shared store is its own entry: a fresh file behind it leaves the folder settled", t => {
  const cache = cacheFixture(t), shared = mkdtempSync(join(tmpdir(), "full-check-shared-"));
  t.after(() => rmSync(shared, { recursive: true, force: true }));
  // The shared corpus or package store a run linked to is written by others today.
  mkdirSync(join(shared, ".git"));writeFileSync(join(shared, ".git/FETCH_HEAD"), "now\n");
  const old = new Date(NOW - 2 * DAY);
  mkdirSync(join(cache, "nts-messages/run-linked/checkout"), { recursive: true });
  symlinkSync(shared, join(cache, "nts-messages/run-linked/checkout/corpus"));
  lutimesSync(join(cache, "nts-messages/run-linked/checkout/corpus"), old, old);
  utimesSync(join(cache, "nts-messages/run-linked/checkout"), old, old);
  utimesSync(join(cache, "nts-messages/run-linked"), old, old);
  // Control: the same folder with a fresh file of its own is still written.
  mkdirSync(join(cache, "nts-messages/run-written/checkout"), { recursive: true });
  symlinkSync(shared, join(cache, "nts-messages/run-written/checkout/corpus"));
  lutimesSync(join(cache, "nts-messages/run-written/checkout/corpus"), old, old);
  writeFileSync(join(cache, "nts-messages/run-written/checkout/log"), "now\n");
  utimesSync(join(cache, "nts-messages/run-written/checkout"), old, old);
  utimesSync(join(cache, "nts-messages/run-written"), old, old);
  const removable = count(input(t, { cache }), KEEP).removable.map(one => one.path);
  assert.ok(removable.includes(join(cache, "nts-messages/run-linked")), "a link's target is not walked");
  assert.ok(!removable.includes(join(cache, "nts-messages/run-written")), "a fresh file of the folder's own keeps it");
  assert.deepEqual(sweep([{ path: join(cache, "nts-messages/run-linked"), why: "old" }], cache, CLOCK), ["swept ~/.cache/nts-messages/run-linked: old"]);
  assert.ok(existsSync(join(shared, ".git/FETCH_HEAD")), "the sweep removes the link, never what it points to");
});

test("every keep.json row that names a writer is still written by it", () => {
  const root = fileURLToPath(new URL("../..", import.meta.url)), stale: string[] = [];
  const walk = (prefix: string, rows: Record<string, Keep>) => {
    for (const [name, row] of Object.entries(rows)) {
      const path = prefix ? `${prefix}/${name}` : name;
      if ("writer" in row && row.writer && !writerNames(root, row.writer, path)) stale.push(`${path}: ${row.writer}`);
      if ("folders" in row) walk(path, row.folders);
    }
  };
  walk("", readKeep());
  assert.deepEqual(stale, [], "a row whose writer no longer names its folder names the folder's current writer, or goes");
});

test("the sweep removes real folders inside the cache, read-only ones too, and keeps a link or a path outside it", t => {
  const cache = cacheFixture(t), outside = mkdtempSync(join(tmpdir(), "full-check-outside-"));
  t.after(() => rmSync(outside, { recursive: true, force: true }));
  mkdirSync(join(cache, "nts-messages/run-old/captured"), { recursive: true });
  writeFileSync(join(cache, "nts-messages/run-old/captured/input"), "x");
  chmodSync(join(cache, "nts-messages/run-old/captured"), 0o500);
  writeFileSync(join(outside, "keep"), "y");
  symlinkSync(outside, join(cache, "nts-messages/run-link"));
  const lines = sweep([
    { path: join(cache, "nts-messages/run-old"), why: "old" },
    { path: join(cache, "nts-messages/run-link"), why: "a link" },
    { path: outside, why: "outside" },
  ], cache, CLOCK);
  assert.deepEqual(lines.map(line => line.replace(/: .*$/, "")), [
    "swept ~/.cache/nts-messages/run-old", "kept ~/.cache/nts-messages/run-link", `kept ~/.cache/${join("..", outside.split("/").pop()!)}`]);
  assert.match(lines[1]!, /not a real folder$/);
  assert.match(lines[2]!, /outside ~\/\.cache$/);
  assert.equal(existsSync(join(cache, "nts-messages/run-old")), false);
  assert.equal(existsSync(join(outside, "keep")), true, "a link is never followed");
});


for(const code of ['ENOENT','ENODEV','ESRCH','EACCES'])for(const operation of ['stat','cgroup.events'])
test(`the count observes a listed foreign slice retiring at ${operation}: ${code}`,t=>{
  const group='/foreign/job.slice',calls:string[]=[];
  const files:CgroupFiles={inode:()=>{calls.push('stat');if(operation==='stat')throw Object.assign(Error('supplied '+code),{code});return '847';},text:(_group,file)=>{calls.push(file);throw Object.assign(Error('supplied '+code),{code});},children:()=>[]};
  const observation=new CgroupObservations(files);
  if(code==='EACCES'){
    assert.throws(()=>populated(group,observation),error=>error instanceof HostObservationError&&!(error instanceof CgroupDeparted)&&error.message.includes(group)&&error.message.includes(operation)&&error.message.includes(code));
  }else{
    const stillPopulated=populated(group,observation);assert.equal(stillPopulated,false);
    const slice:Slice={unit:'ntsforeign847.slice',active:true,populated:stillPopulated,bindsTo:['foreign-active.service'],ageMs:7_200_000};
    const result=count(input(t,{slices:[slice],activeUnits:['foreign-active.service']}),KEEP);
    assert.deepEqual(result.red.filter(line=>line.startsWith('slice ')),[],'a disappearing foreign child does not interrupt the count or invent a leftover');
    assert.equal(result.notes.some(line=>line.includes('user manager')),false);
  }
  assert.deepEqual(calls,operation==='stat'?['stat']:['stat','cgroup.events']);
});

test('an unknown unlisted slice is still a named observation failure',()=>{
  const files:CgroupFiles={inode:()=>{throw Object.assign(Error('unknown slice'),{code:'ENOENT'});},text:()=>{throw Error('unexpected read');},children:()=>[]};
  const observation=new CgroupObservations(files);
  assert.throws(()=>observation.populated('/unknown'),error=>error instanceof HostObservationError&&!(error instanceof CgroupDeparted)&&error.message.includes('/unknown'));
});

test('the count names retained pool target siblings and known writers without deleting them',t=>{
  const cache=cacheFixture(t),tree=join(cache,'nts-pool/1');
  for(const name of ['nts-dev','clippy','test-scratch','tmp','919-probe.log','gate-costs','gate-scope-owner.json','gate-scope-owner.json.lock','.gate-run.lock','tooling-types.tsbuildinfo'])mkdirSync(join(tree,'target',name),{recursive:true});
  const result=count(input(t,{cache}),KEEP),lines=(result.notices??[]).join('\n');
  assert.ok(!lines.includes('nts-pool/1/target/tmp'),'Cargo owns target/tmp');
  for(const name of ['test-scratch','919-probe.log','gate-costs'])assert.ok(lines.includes('nts-pool/1/target/'+name),lines);
  assert.match(lines,/compiler\/test-support\/scratch.rs/);assert.match(lines,/historical issue #919/);assert.match(lines,/tooling\/gate\/step-scheduling.ts/);
  for(const [name,writer] of [['gate-scope-owner.json','tooling/gate/run.mjs; tooling/landing/run.ts'],['gate-scope-owner.json.lock','tooling/gate/run.mjs; tooling/landing/run.ts'],['.gate-run.lock','tooling/gate/run.mjs'],['tooling-types.tsbuildinfo','tooling/tsconfig.json']])assert.ok(lines.includes('target/'+name+': retained target sibling; writer: '+writer),lines);
  assert.ok(result.removable.every(row=>!row.path.startsWith(join(tree,'target'))));
  assert.ok(existsSync(join(tree,'target/test-scratch')));
});

test('only a manifest-backed owner trash checkout layout is a registered pool worktree',t=>{
  const cache=cacheFixture(t),root=join(cache,'nts-pool',DISK_TRASH),entry=join(root,'00000000-0000-0000-0000-000000000000');
  mkdirSync(join(entry,'payload'),{recursive:true});
  assert.equal(poolWorktree(join(entry,'payload'),cache),null,'missing manifest remains red');
  writeFileSync(join(entry,'manifest.json'),'{}');
  assert.equal(poolWorktree(join(entry,'payload'),cache),'disk reclamation trash (pool.ts status)');
  for(const suffix of ['/foreign/payload','/00000000-0000-0000-0000-000000000000/payload/nested','/00000000-0000-0000-0000-000000000000/other'])assert.equal(poolWorktree(root+suffix,cache),null);
});

test("a manifest-backed missing trash payload remains the reclamation owner's registration",t=>{
  const cache=cacheFixture(t),entry=join(cache,'nts-pool',DISK_TRASH,'00000000-0000-0000-0000-000000000000'),payload=join(entry,'payload');mkdirSync(entry,{recursive:true});
  const fixture=input(t,{cache,worktrees:[{path:payload,head:MAIN,prunable:true}]});
  assert.ok(count(fixture,KEEP).red.some(line=>line.startsWith('worktree '+payload)));
  writeFileSync(join(entry,'manifest.json'),'{}');
  assert.equal(count(fixture,KEEP).red.some(line=>line.startsWith('worktree '+payload)),false);
});

/** KEEP with a declared non-pool target: pinned.sh's, written from its tree. */
const TARGET_KEEP:Record<string,Keep>={...KEEP,'nts-gate':{...KEEP['nts-gate']!,targets:{target:'tree'}}};
const MANIFEST='[workspace]\n[profile.nts-dev]\ndebug=0\n';
function profile(target:string,name:string,tree?:string):string{
  const path=join(target,name);mkdirSync(path,{recursive:true});writeFileSync(join(path,'built'),'artifact');
  if(tree&&(name==='nts-dev'||name==='clippy'))completeBuild(tree,name,path);
  return path;
}

test('a declared target outside the pool reports its unbuilt profile by kind; current, unmarked and release profiles stay protected',t=>{
  const cache=cacheFixture(t),tree=join(cache,'nts-gate/tree'),target=join(cache,'nts-gate/target');
  writeFileSync(join(tree,'Cargo.toml'),MANIFEST);
  profile(target,'debug');profile(target,'nts-dev',tree);profile(target,'clippy');profile(target,'release');
  // Control: the same unbuilt profile in a folder no rule declares a target.
  profile(join(cache,'nts-landing/target'),'debug');
  const red=count(input(t,{cache}),TARGET_KEEP).red.filter(line=>line.includes('obsolete-profile'));
  assert.deepEqual(red,[`~/.cache/nts-gate/target/debug: obsolete-profile (${DEBUG_PROFILE_REASON})`]);
  const rows=targetInventory(cache,TARGET_KEEP).find(row=>row.target===target);
  assert.ok(rows&&'profiles' in rows,JSON.stringify(rows));
  assert.deepEqual(rows.profiles.map(row=>[row.profile,row.state]),[['debug','obsolete'],['nts-dev','current'],['clippy','unknown']]);
  assert.equal(rows.release,true);
  // The tree's build policy moves on: its old completed generation is obsolete.
  writeFileSync(join(tree,'Cargo.toml'),MANIFEST.replace('debug=0','debug=1'));
  const moved=count(input(t,{cache}),TARGET_KEEP).red.filter(line=>line.includes('obsolete-profile'));
  assert.deepEqual(moved,[`~/.cache/nts-gate/target/debug: obsolete-profile (${DEBUG_PROFILE_REASON})`,
    '~/.cache/nts-gate/target/nts-dev: obsolete-profile (completion marker names an older generation than its tree builds now)']);
  for(const name of ['debug','nts-dev','clippy','release'])assert.ok(existsSync(join(target,name)),'the count deletes nothing: '+name);
});

test("each pool slot's target is judged against that slot's own build policy; a task's slot is a notice, a free slot red",t=>{
  const cache=cacheFixture(t),one=join(cache,'nts-pool/1'),two=join(cache,'nts-pool/2');
  for(const tree of [one,two]){writeFileSync(join(tree,'Cargo.toml'),MANIFEST);profile(join(tree,'target'),'nts-dev',tree);profile(join(tree,'target'),'debug');}
  writeFileSync(join(one,'Cargo.toml'),MANIFEST.replace('debug=0','debug=1'));
  const oneLines=[`~/.cache/nts-pool/1/target/debug: obsolete-profile (${DEBUG_PROFILE_REASON})`,
    '~/.cache/nts-pool/1/target/nts-dev: obsolete-profile (completion marker names an older generation than its tree builds now)'];
  const twoLines=[`~/.cache/nts-pool/2/target/debug: obsolete-profile (${DEBUG_PROFILE_REASON})`];
  const judged=(value:CountInput)=>{const result=count(value,KEEP);
    return {red:result.red.filter(line=>line.includes('obsolete-profile')),notices:(result.notices??[]).filter(line=>line.includes('obsolete-profile'))};};
  // Slot 1 is compiler/a-task's tree in the fixture; slot 2 is free.
  assert.deepEqual(judged(input(t,{cache})),{red:twoLines,notices:oneLines.map(line=>line+'; held by task branch compiler/a-task, whose worker alone acts on it')});
  // Control: the same slot, its task gone, is free and red.
  const free=input(t,{cache});free.worktrees=free.worktrees.filter(tree=>tree.path!==one);
  assert.deepEqual(judged(free),{red:[...oneLines,...twoLines],notices:[]});
});

test("the retained service targets' incremental state is reported against its bound, with the last retention, and red over it",t=>{
  const cache=cacheFixture(t),keep:Record<string,Keep>={...TARGET_KEEP,'nts-landing':{...KEEP['nts-landing']!,targets:{target:'tree'}},'nts-full-check':{...KEEP['nts-full-check']!,targets:{target:'tree'}}};
  const crate=(target:string,profile:string,bytes:number)=>{const dir=join(cache,target,profile,'incremental','unit-0abc','s-a-b-c');mkdirSync(dir,{recursive:true});writeFileSync(join(dir,'work.o'),'x'.repeat(bytes));};
  crate('nts-landing/target','nts-dev',64*1024);crate('nts-landing/target','clippy/debug',4096);crate('nts-full-check/target','nts-dev',4096);
  // Control: a declared target no owner retains has no line, whatever it holds.
  crate('nts-gate/target','nts-dev',64*1024);
  for(const name of CARGO_PROFILE_LOCKS)writeFileSync(join(cache,'nts-landing/target/nts-dev',name),'');
  retainIncremental(join(cache,'nts-landing/target/nts-dev'),{host:{now:()=>0,wallNow:()=>NOW}});
  const lines=(bound:number)=>{const result=count(input(t,{cache,incrementalBounds:{'nts-dev':bound,clippy:bound}}),keep);
    const mine=(rows:string[])=>rows.filter(line=>line.includes(' incremental '));return {red:mine(result.red),notes:mine(result.notes)};};
  const under=lines(2**30);
  assert.deepEqual(under.red,[]);
  assert.deepEqual(under.notes.map(line=>line.split(':')[0]),['~/.cache/nts-landing/target/nts-dev/incremental','~/.cache/nts-landing/target/clippy/debug/incremental','~/.cache/nts-full-check/target/nts-dev/incremental']);
  assert.match(under.notes[0]!,/nts-dev incremental 0\.00 GiB of its 1\.00 GiB bound, 1 crate dirs; last retention .*: kept 1, removed 0 dirs and 0 sessions/);
  assert.match(under.notes[1]!,/no retention recorded$/);
  const over=lines(32*1024);
  assert.deepEqual(over.red.map(line=>line.split(':')[0]),['~/.cache/nts-landing/target/nts-dev/incremental'],'only the profile over its bound is red');
});

test('the count reports per-issue scratch against the budget only on full-check devices',t=>{
  const cache=cacheFixture(t),GiB=2**30,paths=fullCheckLayout(cache);
  const current=join(cache,'nts-scratch/123'),legacy=join(cache,'nts-123-scratch'),elsewhere=join(cache,'nts-scratch/456'),data=join(cache,'data');
  for(const path of [current,legacy,elsewhere,paths.tree,paths.target])mkdirSync(path,{recursive:true});
  const disk=(path:string)=>{
    const onData=[paths.tree,paths.target,current,legacy].includes(path);
    return {mount:onData?data:'/',freeBytes:19*GiB,freeInodes:1000};
  };
  const filesystems=['/',data].map(mount=>({mount,device:mount,freeBytes:19*GiB,floorBytes:40*GiB,lowBytes:52*GiB,highBytes:64*GiB}));
  const reads:string[]=[],sizes=new Map([[current,30],[legacy,11],[elsewhere,76]]);
  const census=measureDiskCensus([legacy],filesystems,{disk,now:()=>0,censusAllocatedBytes:path=>{
    reads.push(path);
    return sizes.get(path)!*GiB;
  }},{now:()=>new Date(NOW),issueScratch:{cache,paths:[current,legacy,elsewhere]}});
  writeFileSync(paths.diskCensus,JSON.stringify(census));
  assert.deepEqual(reads,[legacy,legacy,current],'both paths are measured in the scratch pass, and the other filesystem needs no walk');
  const owned=input(t,{cache,disk:{filesystems:()=>filesystems,census:()=>readDiskCensus(paths.diskCensus)}});
  const report=countSurvey(owned,KEEP);
  const lines=report.red.filter(line=>line.startsWith('issue scratch budget:'));
  assert.deepEqual(lines,[
    `issue scratch budget: #123 measured 41.00 GiB against 40 GiB on ${data} (${data}), census ${census.at}; `+
    `${current} (30.00 GiB as of ${census.at}), ${legacy} (11.00 GiB as of ${census.at}). Worker to release disposable build products.`,
  ]);
  assert.deepEqual(report.removable,[]);
  const prior=new Date(NOW-86_400_000).toISOString();
  for(const state of ['deferred','incomplete'] as const){
    const moved={...census,issueScratch:{...census.issueScratch!,filesystems:census.issueScratch!.filesystems.map(row=>({
      ...row,complete:false,holders:row.holders.map(holder=>holder.path===legacy?{...holder,state,size:{bytes:30*GiB,at:prior}}:holder),
    }))}};
    writeFileSync(paths.diskCensus,JSON.stringify(moved));
    const partial=countSurvey(owned,KEEP);
    assert.deepEqual(partial.red.filter(line=>line.startsWith('issue scratch budget:')),[]);
    assert.ok(partial.notes.includes(`issue scratch budget: #123 incomplete on ${data} (${data}), census ${census.at}; ${legacy} (${state})`));
  }
  assert.deepEqual(reads,[legacy,legacy,current],'the count uses the census without walking scratch');
});

for(const fits of [true,false])test(fits
  ?'the scratch census recovers a deferred issue by rotating both paths on the device together'
  :'an issue that cannot fit in the scratch pass yields its next turn',t=>{
  const cache=cacheFixture(t),paths=fullCheckLayout(cache),GiB=2**30,minute=60_000;
  const targetDevice=join(cache,'data'),first=join(cache,'nts-scratch/1728'),last=join(cache,'nts-scratch/1737');
  const legacy=join(cache,'nts-1734-scratch'),current=join(cache,'nts-scratch/1734');
  const scratch=[first,legacy,current,last];
  for(const path of scratch)mkdirSync(path,{recursive:true});
  const disk=(path:string)=>({mount:scratch.includes(path)||path===paths.target?targetDevice:'/',freeBytes:19*GiB,freeInodes:1000});
  const filesystems=['/',targetDevice].map(mount=>({mount,device:mount,freeBytes:19*GiB,floorBytes:40*GiB,lowBytes:52*GiB,highBytes:64*GiB}));
  const surveyInput=input(t,{cache,disk:{filesystems:()=>filesystems,census:()=>readDiskCensus(paths.diskCensus)}});
  const turns=Array.from({length:4},(_,day)=>{
    let clock=0;
    const attempted:string[]=[];
    const census=measureDiskCensus([paths.home],filesystems,{disk,now:()=>clock,censusAllocatedBytes:(path,remaining)=>{
      if(path===paths.home){clock+=20*minute;return 0;}
      attempted.push(path);
      const duration=!fits&&(path===legacy||path===current)?200_000:2.5*minute;
      clock+=Math.min(duration,remaining);
      if(duration>remaining)throw Error('fixture walk exceeded remaining budget');
      return 30*GiB;
    }},{deadline:25*minute,now:()=>new Date(NOW+day*DAY+clock),previous:readDiskCensus(paths.diskCensus),issueScratch:{cache,paths:scratch}});
    writeFileSync(paths.diskCensus,JSON.stringify(census));
    const report=countSurvey(surveyInput,KEEP);
    const pair=census.issueScratch!.filesystems.find(row=>row.device===targetDevice)!.holders.filter(row=>row.path===legacy||row.path===current);
    return {attempted,pending:census.issueScratch!.pending,pair,
      red:report.red.filter(line=>line.startsWith('issue scratch budget: #1734')),
      notes:report.notes.filter(line=>line.startsWith('issue scratch budget: #1734'))};
  });
  t.diagnostic(JSON.stringify(turns.map(turn=>({attempted:turn.attempted.map(path=>path.slice(cache.length+1)),
    pair:turn.pair.map(({state})=>state),breach:turn.red.length}))));
  const [cutShort,retry,other,later]=turns;
  assert.deepEqual(cutShort!.attempted,[first,legacy]);
  assert.deepEqual(cutShort!.pending,[legacy,current,last]);
  assert.deepEqual(cutShort!.pair.map(row=>[row.state,row.size]),[['deferred',null],['deferred',null]]);
  assert.deepEqual(cutShort!.red,[]);
  assert.match(cutShort!.notes[0]!,/incomplete/);
  assert.deepEqual(retry!.attempted,[legacy,current]);
  assert.deepEqual(other!.attempted,[last,first],'the unrelated issues also get a turn');
  assert.deepEqual(later!.attempted,[legacy,current]);
  if(fits){
    for(const turn of [retry!,later!]){
      assert.deepEqual(turn.pair.map(row=>row.state),['measured','measured']);
      assert.equal(turn.pair[0]!.size?.at,turn.pair[1]!.size?.at,'the whole issue has one observation time');
      assert.match(turn.red[0]!,/#1734 measured 60\.00 GiB against 40 GiB/);
      assert.deepEqual(turn.notes,[]);
    }
  }else{
    assert.deepEqual(retry!.pair.map(row=>[row.state,row.size]),[['incomplete',null],['incomplete',null]]);
    assert.equal(turns.some(turn=>turn.red.length>0),false);
  }
});

test('scratch on another full-check device takes a separate turn for the same issue',t=>{
  const cache=cacheFixture(t),paths=fullCheckLayout(cache),GiB=2**30,minute=60_000;
  const legacy=join(cache,'nts-1734-scratch'),current=join(cache,'nts-scratch/1734'),data=join(cache,'data');
  for(const path of [legacy,current])mkdirSync(path,{recursive:true});
  const disk=(path:string)=>({mount:path===current||path===paths.target?data:'/',freeBytes:19*GiB,freeInodes:1000});
  const filesystems=['/',data].map(mount=>({mount,device:mount,freeBytes:19*GiB,floorBytes:40*GiB,lowBytes:52*GiB,highBytes:64*GiB}));
  let clock=0;
  const census=measureDiskCensus([paths.home],filesystems,{disk,now:()=>clock,censusAllocatedBytes:(path,remaining)=>{
    const duration=(path===paths.home?20:3)*minute;
    clock+=Math.min(duration,remaining);
    if(duration>remaining)throw Error('fixture walk exceeded remaining budget');
    return 50*GiB;
  }},{deadline:25*minute,now:()=>new Date(NOW+clock),issueScratch:{cache,paths:[legacy,current]}});
  const report=countSurvey(input(t,{cache,disk:{filesystems:()=>filesystems,census:()=>census}}),KEEP);
  assert.equal(report.red.filter(line=>line.startsWith('issue scratch budget: #1734')).length,1);
  assert.match(report.red.find(line=>line.startsWith('issue scratch budget: #1734'))!,/#1734 measured 50\.00 GiB/);
  assert.equal(report.notes.filter(line=>line.startsWith('issue scratch budget: #1734 incomplete')).length,1);
});

test('the daily census ranks outer holders by each device share and the hourly count reads its age',t=>{
  const cache=cacheFixture(t),GiB=2**30;
  const data=join(cache,'data'),pool=join(cache,'nts-pool'),target=join(cache,'nts-full-check/target');
  const mixed=join(cache,'nts-full-check'),reentry=join(target,'root-mount'),failed=join(cache,'nts-unreadable');
  for(const path of [data,reentry,failed])mkdirSync(path,{recursive:true});
  const mounts=`1 0 8:1 / / rw - ext4 root rw\n2 1 8:2 / ${data} rw - ext4 data rw\n`+
    `3 1 8:2 /pool ${pool} rw - ext4 data rw\n4 1 8:2 /target ${target} rw - ext4 data rw\n`+
    `5 4 8:1 /root-mount ${reentry} rw - ext4 root rw`;
  const observe=(path:string)=>{
    const under=(root:string)=>path===root||path.startsWith(root+'/');
    const onData=[data,pool,target].some(under)&&!under(reentry);
    return {...diskMount(path,onData?'8:2':'8:1',mounts),freeBytes:(onData?16:64)*GiB,freeInodes:1000};
  };
  const env=ownMemory(join(cache,'disk-observations'));
  const calls:string[]=[];
  const bytes=new Map([[mixed,3],[pool,11],[target,7],[reentry,2]]);
  const host={...hostObservations(env),disk:observe,censusAllocatedBytes:(path:string)=>{
    calls.push(path);
    const size=bytes.get(path);
    if(size===undefined)throw Error('fixture could not read allocated blocks');
    return size*GiB;
  }};
  const floors=['/',data].map(mount=>({mount,floorBytes:40*GiB,lowBytes:52*GiB,highBytes:64*GiB}));
  const capacity=new DiskCapacity({host,floors,pool:null});
  const file=fullCheckLayout(cache).diskCensus;
  const run=()=>count(input(t,{cache,disk:{filesystems:()=>capacity.filesystems(),census:()=>readDiskCensus(file)}}),KEEP);
  const absent=run();
  assert.equal(absent.notices?.filter(line=>line.includes('largest holders unmeasured')).length,2);
  assert.ok(absent.notes.includes(`disk census missing: ${file} (check nts-full-check-disk-census.timer)`));
  assert.deepEqual(calls,[],'the hourly count has no sizing observation');

  const at='2026-11-04T03:10:00.000Z';
  const child=join(mixed,'same-device');mkdirSync(child);
  const census=measureDiskCensus([mixed,target,pool,failed,child],capacity.filesystems(),host,{now:()=>new Date(at)});
  assert.deepEqual(calls,[mixed,reentry,target,pool,failed],'a nested holder is only walked when it is needed as a foreign boundary');
  assert.deepEqual(census.filesystems.map(row=>row.holders.map(({path,size})=>[path,size?size.bytes/GiB:null])),[
    [[mixed,5],[failed,null]],[[pool,11],[mixed,7]],
  ]);
  assert.deepEqual(census.filesystems.map(row=>row.complete),[false,true]);
  writeFileSync(file,JSON.stringify(census));
  const result=run();
  const lines=result.notices??[];
  const rootAt=lines.findIndex(line=>line.startsWith('disk / (8:1)'));
  const dataAt=lines.findIndex(line=>line.startsWith(`disk ${data} (8:2)`));
  assert.ok(rootAt>=0&&dataAt>rootAt,lines.join('\n'));
  assert.equal(lines.filter(line=>line.startsWith('disk ')).length,2,'bind aliases share the data row');
  assert.match(lines[rootAt]!,/64\.00 GiB free, 40\.00 GiB floor, 52\.00\/64\.00 GiB low\/high watermarks, 0 promised/);
  assert.match(lines[dataAt]!,/16\.00 GiB free/);
  const time='as of 2026-11-04 03:10 UTC (2d 8h old)';
  assert.ok(lines.slice(rootAt,dataAt).includes(`  5.00 GiB ${mixed} (${time})`));
  assert.ok(lines.slice(rootAt,dataAt).includes(`  holder census incomplete (${time})`));
  assert.ok(lines.slice(rootAt,dataAt).includes(`  1 other holder(s) (0 measured, 1 unmeasured, 0 deferred, 1 incomplete). See ${file}`));
  assert.ok(lines.slice(dataAt).includes(`  7.00 GiB ${mixed} (${time})`));
  assert.ok(result.notes.includes(`disk census has 1 observation note(s) (${time}). See ${file}`));
  assert.ok(readDiskCensus(file)?.notes.includes(`disk holder ${failed} unmeasured: fixture could not read allocated blocks`));
  writeFileSync(file,JSON.stringify({...census,filesystems:census.filesystems.map(row=>({...row,holders:[]}))}));
  const empty=run().notices??[];
  assert.ok(empty.includes(`  no declared holders (${time})`));
  assert.equal(empty.filter(line=>line.includes('largest holders unmeasured')).length,1,'only the incomplete root device is unmeasured');
  writeFileSync(file,JSON.stringify({...census,filesystems:census.filesystems.slice(0,1)}));
  assert.ok(run().notices?.includes(`  largest holders unmeasured (filesystem absent from census ${time})`));
  writeFileSync(file,JSON.stringify({version:1,at,notes:[],filesystems:[
    {device:'8:1',mount:'/',complete:true,holders:[{path:mixed,bytes:5*GiB}]},
    {device:'8:2',mount:data,complete:true,holders:[]},
  ]}));
  assert.ok(run().notices?.includes(`  5.00 GiB ${mixed} (${time})`),'the older snapshot keeps its last measured size and date');
  assert.ok(run().notices?.includes(`  no declared holders (${time})`));
  assert.equal(calls.length,5,'a stale census also reads the record without walking the holders');
});

test('census holder walks consume one monotonic budget, including time used before the first walk',t=>{
  const cache=cacheFixture(t),first=join(cache,'nts-full-check'),next=join(cache,'nts-pool');
  const disk=()=>({mount:'/',freeBytes:100,freeInodes:10});
  const filesystems=[{mount:'/',device:'/',freeBytes:100,floorBytes:10,lowBytes:20,highBytes:30}];
  let time=100_000;
  const budgets:number[]=[];
  const host={disk,now:()=>time,censusAllocatedBytes:(_path:string,remaining:number)=>{
    budgets.push(remaining);time+=Math.min(600_000,remaining);return 4096;
  }};
  const census=measureDiskCensus([first,next,join(cache,'nts-landing')],filesystems,host,{deadline:1_000_000});
  assert.deepEqual(budgets,[900_000,300_000]);
  assert.equal(census.filesystems[0]?.complete,false);
  assert.equal(census.filesystems[0]?.holders.filter(holder=>holder.size).length,2);
  assert.deepEqual(census.pending,[next]);
  assert.ok(census.notes.includes('disk census deferred 1 holder(s) to the next run when its walk budget ended'));
});

test('three daily census turns carry deferred holders forward and retain a timed-out holder’s dated size',t=>{
  const cache=cacheFixture(t),GiB=2**30;
  const giant=join(cache,'nts-dependencies'),first=join(cache,'nts-full-check'),second=join(cache,'nts-pool');
  mkdirSync(giant);
  const disk=()=>({mount:'/',freeBytes:100,freeInodes:10});
  const filesystems=[{mount:'/',device:'/',freeBytes:100,floorBytes:10,lowBytes:20,highBytes:30}];
  const start=Date.parse('2026-11-04T03:10:00Z');
  const file=fullCheckLayout(cache).diskCensus;
  const size=(path:string)=>path===giant?90:5;
  const turn=(day:number)=>{
    let clock=0;
    const attempted:string[]=[];
    const host={disk,now:()=>clock,censusAllocatedBytes:(path:string,budget:number)=>{
      attempted.push(path);
      if(path===giant&&day===1){clock+=budget;throw Error('fixture allocation bound');}
      clock+=path===giant?(day===0?90:65):10;
      return size(path)*GiB;
    }};
    const record=measureDiskCensus([giant,first,second],filesystems,host,{deadline:100,previous:readDiskCensus(file),
      now:()=>new Date(start+day*DAY+clock)});
    writeFileSync(file,JSON.stringify(record));
    const hourly=count(input(t,{cache,now:start+day*DAY+200,disk:{filesystems:()=>filesystems,census:()=>readDiskCensus(file)}}),KEEP);
    return {record,attempted,notices:hourly.notices??[]};
  };

  const day1=turn(0);
  assert.deepEqual(day1.attempted,[giant,first]);
  assert.deepEqual(day1.record.pending,[second]);
  assert.ok(day1.notices.includes(`  1 other holder(s) (0 measured, 1 unmeasured, 1 deferred, 0 incomplete). See ${file}`));
  const day2=turn(1);
  assert.deepEqual(day2.attempted,[second,giant]);
  assert.deepEqual(day2.record.pending,[first]);
  assert.ok(day2.notices.includes(`  90.00 GiB ${giant} (as of 2026-11-04 03:10 UTC (1d 0h old)) (incomplete today)`));
  assert.ok(day2.notices.includes(`  5.00 GiB ${first} (as of 2026-11-04 03:10 UTC (1d 0h old)) (deferred to next census)`));
  assert.ok(day2.notices.includes(`  5.00 GiB ${second} (as of 2026-11-05 03:10 UTC (0h 0m old))`));
  const day3=turn(2);
  assert.deepEqual(day3.attempted,[first,giant,second]);
  assert.deepEqual(day3.record.pending,[]);
  assert.ok(day3.record.filesystems[0]?.complete);
  assert.ok(day3.notices.includes(`  90.00 GiB ${giant} (as of 2026-11-06 03:10 UTC (0h 0m old))`));
});

test('the hourly report shows five measured holders per device and summarizes the complete record',t=>{
  const cache=cacheFixture(t),file=fullCheckLayout(cache).diskCensus,GiB=2**30;
  const at='2026-11-06T03:10:00.000Z',older='2026-11-05T03:10:00.000Z';
  const disks=['/','/mnt/nts-data'].map((mount,i)=>({mount,device:`8:${i+1}`,freeBytes:64*GiB,floorBytes:40*GiB,lowBytes:52*GiB,highBytes:64*GiB}));
  const census:DiskCensus={version:2,at,pending:[],notes:['detailed timeout','detailed permission error'],filesystems:disks.map(({mount,device})=>{
    const path=(n:number)=>join(cache,device,`holder-${n}`);
    return {mount,device,complete:false,holders:[
      ...[1,3,7,2,5,4,6].map((n):DiskCensus['filesystems'][number]['holders'][number]=>({path:path(n),
        size:{bytes:n*GiB,at:n===7?older:at},state:n===7?'incomplete':n===6||n===1?'deferred':'measured'})),
      {path:path(8),size:null,state:'deferred'},{path:path(9),size:null,state:'deferred'},{path:path(10),size:null,state:'incomplete'},
    ]};
  })};
  writeFileSync(file,JSON.stringify(census));
  const result=count(input(t,{cache,disk:{filesystems:()=>disks,census:()=>readDiskCensus(file)}}),KEEP);
  const notices=result.notices??[];
  for(const {device} of disks){
    const rows=notices.filter(line=>line.includes(join(cache,device)));
    assert.deepEqual(rows.map(line=>/holder-(\d+)/.exec(line)?.[1]),['7','6','5','4','3']);
    assert.match(rows[0]!,/as of 2026-11-05 03:10 UTC \(1d 8h old\).*\(incomplete today\)$/);
    assert.match(rows[1]!,/\(deferred to next census\)$/);
  }
  const summary=`  5 other holder(s) (2 measured, 3 unmeasured, 3 deferred, 1 incomplete). See ${file}`;
  assert.equal(notices.filter(line=>line===summary).length,2);
  assert.deepEqual(result.notes.filter(line=>line.startsWith('disk census has')),[`disk census has 2 observation note(s) (as of 2026-11-06 03:10 UTC (8h 50m old)). See ${file}`]);
  assert.ok(!result.notes.some(line=>line.includes('detailed')));
  assert.deepEqual(readDiskCensus(file),census,'the bounded display keeps the full record for rotation');
});

test('a census row follows its floor anchor across a reboot that renumbers the device, and an old census is named stale',t=>{
  const cache=cacheFixture(t),file=fullCheckLayout(cache).diskCensus,GiB=2**30;
  const at='2026-11-06T03:10:00.000Z',hour=3_600_000;
  // The census ran in the previous boot: the data disk was 259:8 then and is 259:6 now.
  const census:DiskCensus={version:2,at,pending:[],notes:[],filesystems:[
    {mount:'/',device:'259:2',complete:true,holders:[{path:join(cache,'nts-pool'),state:'measured',size:{bytes:160*GiB,at}}]},
    {mount:'/mnt/nts-data',device:'259:8',complete:true,holders:[
      {path:join(cache,'nts-scratch'),state:'measured',size:{bytes:385*GiB,at}},
      {path:join(cache,'nts-full-check'),state:'measured',size:{bytes:36*GiB,at}},
    ]},
  ]};
  writeFileSync(file,JSON.stringify(census));
  const disks=[['/','259:2',58],['/mnt/nts-data','259:6',36]].map(([mount,device,free])=>
    ({mount:mount as string,device:device as string,freeBytes:(free as number)*GiB,floorBytes:40*GiB,lowBytes:52*GiB,highBytes:64*GiB}));
  const run=(age:number)=>count(input(t,{cache,now:Date.parse(at)+age,disk:{filesystems:()=>disks,census:()=>readDiskCensus(file)}}),KEEP);
  const stale=run(3*24*hour+5*hour),notices=stale.notices??[];
  const old='as of 2026-11-06 03:10 UTC (3d 5h old)';
  const dataAt=notices.indexOf(`disk /mnt/nts-data (259:6): 36.00 GiB free, 40.00 GiB floor, 52.00/64.00 GiB low/high watermarks, 0 promised`);
  assert.ok(dataAt>0,notices.join('\n'));
  assert.deepEqual(notices.slice(dataAt+1,dataAt+3),[`  385.00 GiB ${join(cache,'nts-scratch')} (${old})`,`  36.00 GiB ${join(cache,'nts-full-check')} (${old})`]);
  assert.ok(!notices.some(line=>line.includes('largest holders unmeasured')),notices.join('\n'));
  // Control: '/' kept its device number and reads as before.
  const rootAt=notices.indexOf(`disk / (259:2): 58.00 GiB free, 40.00 GiB floor, 52.00/64.00 GiB low/high watermarks, 0 promised`);
  assert.equal(notices[rootAt+1],`  160.00 GiB ${join(cache,'nts-pool')} (${old})`);
  assert.deepEqual(stale.notes.filter(line=>line.startsWith('disk census stale')),[`disk census stale: ${old}; check nts-full-check-disk-census.service`]);
  const fresh=run(2*hour);
  assert.deepEqual(fresh.notes.filter(line=>line.startsWith('disk census stale')),[],'a census from this morning is current');
  // Two rows for one anchor would merge or shadow each other: the record is refused.
  writeFileSync(file,JSON.stringify({...census,filesystems:[...census.filesystems,{...census.filesystems[1]!,device:'259:6'}]}));
  assert.throws(()=>readDiskCensus(file),/invalid disk census/);
});

test('the census carries a holder\'s last size over by anchor when a reboot renumbers its device, and its walk budget starts with the walk',t=>{
  const cache=cacheFixture(t),GiB=2**30,holder=join(cache,'nts-scratch');
  mkdirSync(holder);
  const at='2026-11-06T03:10:00.000Z';
  const previous:DiskCensus={version:2,at,pending:[],notes:[],filesystems:[
    {mount:'/',device:'259:2',complete:true,holders:[]},
    {mount:'/mnt/nts-data',device:'259:8',complete:true,holders:[{path:holder,state:'measured',size:{bytes:385*GiB,at}}]},
  ]};
  const filesystems=[['/','259:2'],['/mnt/nts-data','259:6']].map(([mount,device])=>({mount:mount!,device:device!,freeBytes:36*GiB,floorBytes:40*GiB,lowBytes:52*GiB,highBytes:64*GiB}));
  const disk=()=>({mount:'/mnt/nts-data',freeBytes:36*GiB,freeInodes:10,mountIdentity:{id:'9',device:'259:6',aliases:['/mnt/nts-data'],descendants:[]}});
  // Time before the census starts is not its walk's: the default budget is 25 minutes from the call.
  let clock=7*3_600_000;
  const budgets:number[]=[];
  const host={disk,now:()=>clock,censusAllocatedBytes:(_path:string,remaining:number)=>{budgets.push(remaining);clock+=remaining;throw Error('fixture walk bound');}};
  const record=measureDiskCensus([holder],filesystems,host,{previous,now:()=>new Date(at)});
  assert.deepEqual(budgets,[25*60_000]);
  const data=record.filesystems.find(row=>row.mount==='/mnt/nts-data');
  assert.equal(data?.device,'259:6');
  assert.deepEqual(data?.holders,[{path:holder,state:'incomplete',size:{bytes:385*GiB,at}}],JSON.stringify(record));
  assert.deepEqual(record.filesystems.find(row=>row.mount==='/')?.holders,[],'the root anchor takes nothing of the data anchor\'s rows');
});

test('a disk wait names its filesystem\'s holders from the census by floor anchor, with the census age, and names a device no floor maps',()=>{
  const GiB=2**30,at='2026-12-21T02:20:00.000Z',hour=3_600_000;
  const census:DiskCensus={version:2,at,pending:[],notes:[],filesystems:[
    {mount:'/',device:'259:2',complete:true,holders:[{path:'/home/u/.cache/nts-pool',state:'measured',size:{bytes:160*GiB,at}}]},
    {mount:'/mnt/nts-data',device:'259:8',complete:true,holders:[{path:'/home/u/.cache/nts-scratch',state:'measured',size:{bytes:385*GiB,at}}]},
  ]};
  const wait=(fields:Partial<ReportedDiskWait>):ReportedDiskWait=>({id:'w',pid:1,identity:'1',cgroup:'/run',path:'/home/u/.cache/nts-full-check/target',bytes:0,
    what:'the release build',since:'2026-12-24T07:56:57.917Z',freeBytes:36.3*GiB,floorBytes:40*GiB,holders:[],
    mount:'/home/u/.cache/nts-full-check/target',device:'259:6',...fields});
  const now=Date.parse(at)+3*24*hour+5*hour;
  const live=new Map([['259:2','/'],['259:6','/mnt/nts-data']]);
  // The wait recorded its anchor; this boot numbers the disk 259:6, the census 259:8.
  const anchored=describeFullCheckDiskWait(observedDiskWait(wait({anchor:'/mnt/nts-data'}),census,{now}));
  assert.match(anchored,/largest measured holders \/home\/u\/\.cache\/nts-scratch 385\.0 GiB \(as of 2026-12-21T02:20:00\.000Z\) \(census as of 2026-12-21T02:20:00\.000Z, 3d 5h old, stale\)$/);
  // An older writer recorded no anchor: this boot's mapping places it.
  assert.equal(describeFullCheckDiskWait(observedDiskWait(wait({}),census,{now,anchorOf:device=>live.get(device)})),anchored);
  // Control: a wait on / reads the root row, and a fresh census is not stale.
  const root=describeFullCheckDiskWait(observedDiskWait(wait({anchor:'/',device:'259:2',mount:'/'}),census,{now:Date.parse(at)+2*hour}));
  assert.match(root,/filesystem \/, device 259:2; .*nts-pool 160\.0 GiB .*\(census as of 2026-12-21T02:20:00\.000Z, 2h 0m old\)$/);
  assert.doesNotMatch(root,/nts-scratch|stale/);
  // A device no declared floor maps is named, never placed on '/', and the census it was seen against keeps its date and age.
  const unplaced=describeFullCheckDiskWait(observedDiskWait(wait({device:'259:9'}),census,{now,anchorOf:device=>live.get(device)}));
  assert.match(unplaced,/largest holders unmeasured \(device 259:9 maps to no declared disk floor \(DISK_FLOORS\); census as of 2026-12-21T02:20:00\.000Z, 3d 5h old, stale\)$/);
  assert.doesNotMatch(unplaced,/nts-pool/);
  assert.match(describeFullCheckDiskWait(observedDiskWait(wait({device:'259:9'}),census,{now:Date.parse(at)+2*hour,anchorOf:device=>live.get(device)})),
    /\(device 259:9 maps to no declared disk floor \(DISK_FLOORS\); census as of 2026-12-21T02:20:00\.000Z, 2h 0m old\)$/);
  assert.match(describeFullCheckDiskWait(observedDiskWait(wait({device:'259:9'}),null,{now,anchorOf:device=>live.get(device)})),
    /\(device 259:9 maps to no declared disk floor \(DISK_FLOORS\)\)$/);
  // A root-only census (the data mount absent when it ran), then a data wait at 36 GiB 77 hours later:
  // the census's date, age and stale marker are its own, not its missing row's.
  const rootOnly=describeFullCheckDiskWait(observedDiskWait(wait({anchor:'/mnt/nts-data',freeBytes:36*GiB}),{...census,filesystems:census.filesystems.slice(0,1)},{now}));
  assert.match(rootOnly,/^the release build waits for disk: 36\.0 GiB free, below the 40\.0 GiB floor; filesystem .*; largest holders unmeasured \(filesystem absent from the census as of 2026-12-21T02:20:00\.000Z, 3d 5h old, stale\)$/);
  assert.doesNotMatch(rootOnly,/nts-pool/);
  assert.match(describeFullCheckDiskWait(observedDiskWait(wait({anchor:'/mnt/nts-data'}),{...census,filesystems:census.filesystems.slice(0,1)},{now:Date.parse(at)+2*hour})),
    /\(filesystem absent from the census as of 2026-12-21T02:20:00\.000Z, 2h 0m old\)$/);
  assert.match(describeFullCheckDiskWait(observedDiskWait(wait({anchor:'/mnt/nts-data'}),null,{now})),/largest holders unmeasured \(no census\)$/);
});

/** The last main whose supervisor writes, and whose formatter reads, only
 * the version-1 disk receipt: a measurement started there can hand off to
 * this revision's supervisor, and the installed checkout can read this
 * revision's receipts while verified holds it back. */
const INSTALLED_RECEIPT_REVISION='932ee0dd64ce0716cd62b5dcf69a71bee80b0732';

test('a version-1 disk receipt reads the same across a handoff: the installed and current writers and formatters, in all four pairings',t=>{
  const repo=scratchRepo(t,'disk-receipt-revisions');
  const historical=join(repo.dir,'installed'),staged=join(repo.dir,'staged'),archive=join(repo.dir,'installed.tar');
  mkdirSync(historical);mkdirSync(staged);
  // The installed side is that revision's own code, staged from its tree, never an imitation.
  const exported=spawnTest('git',gitArguments(['archive','--output='+archive,INSTALLED_RECEIPT_REVISION,'--','tooling','results/gate']),
    {cwd:fileURLToPath(new URL('../..',import.meta.url)),env:repo.env,encoding:'utf8'});
  assert.equal(exported.status,0,exported.stderr);
  const extracted=spawnTest('tar',['-xf',archive,'-C',historical],{env:repo.env,encoding:'utf8'});
  assert.equal(extracted.status,0,extracted.stderr);
  copyModuleClosure(['tooling/full-check/disk-census.ts'],staged,{sourceRoot:historical});
  const script=join(staged,'receipt.mjs');
  writeFileSync(script,generatedJavaScript(`
import {describeFullCheckDiskWait,observedDiskWait} from './tooling/full-check/disk-census.ts';
const input=JSON.parse(process.argv[2]);
console.log(JSON.stringify(input.census?observedDiskWait(input.wait,input.census):describeFullCheckDiskWait(input.wait)));
`));
  const installed=(input:{wait:ReportedDiskWait;census?:DiskCensus}):unknown=>{
    const ran=spawnTest(process.execPath,[script,JSON.stringify(input)],{cwd:staged,env:repo.env,encoding:'utf8'});
    assert.equal(ran.status,0,ran.stderr);
    return JSON.parse(ran.stdout);
  };
  // The reviewer's input: the published root census (259:2), and a release build waiting there at 36 GiB.
  const GiB=2**30,at='2026-12-21T02:20:00.000Z',since='2026-12-24T07:56:57.917Z';
  const census:DiskCensus={version:2,at,pending:[],notes:[],filesystems:[
    {mount:'/',device:'259:2',complete:true,holders:[
      {path:'/home/u/.cache/nts-pool',state:'measured',size:{bytes:Math.round(162.6*GiB),at}},
      {path:'/home/u/.cache/nts-landing',state:'measured',size:{bytes:31*GiB,at}}]},
    {mount:'/mnt/nts-data',device:'259:8',complete:true,holders:[{path:'/home/u/.cache/nts-scratch',state:'measured',size:{bytes:385*GiB,at}}]},
  ]};
  const wait:ReportedDiskWait={id:'w',pid:1,identity:'1',cgroup:'/run',path:'/home/u/.cache/nts-full-check/bench-target',bytes:0,
    what:'the release build',since,freeBytes:36*GiB,floorBytes:40*GiB,holders:[],mount:'/',device:'259:2'};
  // Each receipt crosses the handoff as the progress file carries it: JSON.
  const older=installed({wait,census}) as ReportedDiskWait;
  const newer=JSON.parse(JSON.stringify(observedDiskWait({...wait,anchor:'/'},census,{now:Date.parse(since)}))) as ReportedDiskWait;
  // Additive: the version-1 row evidence is byte-for-byte what the installed writer records.
  assert.deepEqual(newer.census,older.census);
  assert.equal(older.censusSeen,undefined);
  const pairs:[string,string][]=[
    ['installed writer, installed formatter',installed({wait:older}) as string],
    ['installed writer, current formatter',describeFullCheckDiskWait(older)],
    ['current writer, installed formatter',installed({wait:newer}) as string],
    ['current writer, current formatter',describeFullCheckDiskWait(newer)],
  ];
  for(const [pair,text] of pairs)
    assert.match(text,/^the release build waits for disk: 36\.0 GiB free, below the 40\.0 GiB floor; filesystem \/, device 259:2; .*largest measured holders \/home\/u\/\.cache\/nts-pool 162\.6 GiB \(as of 2026-12-21T02:20:00\.000Z\), \/home\/u\/\.cache\/nts-landing 31\.0 GiB/,pair);
  // The current formatter gives either writer's receipt the census's date, age and stale marker;
  // an installed receipt's age is the census's age when the wait began.
  for(const [pair,text] of pairs.filter(([pair])=>pair.endsWith('current formatter')))
    assert.match(text,/ \(census as of 2026-12-21T02:20:00\.000Z, 3d 5h old, stale\)$/,pair);
});

test('service and pin targets report their obsolete profiles in red',t=>{
  const cache=cacheFixture(t),keep:Record<string,Keep>={...KEEP,'nts-landing':{...KEEP['nts-landing']!,targets:{target:'tree'}},'nts-pins':{...KEEP['nts-pins']!,targets:{target:'tree'}}};
  profile(join(cache,'nts-landing/target'),'debug');profile(join(cache,'nts-pins/target'),'debug');profile(join(cache,'nts-pins/target'),'release');
  const red=count(input(t,{cache}),keep).red.filter(line=>line.includes('obsolete-profile'));
  assert.deepEqual(red,[`~/.cache/nts-landing/target/debug: obsolete-profile (${DEBUG_PROFILE_REASON})`,`~/.cache/nts-pins/target/debug: obsolete-profile (${DEBUG_PROFILE_REASON})`]);
});

test('a corrupt marker is a named note that protects its target, and a tree without a build policy protects a valid marker',t=>{
  const cache=cacheFixture(t),tree=join(cache,'nts-gate/tree'),target=join(cache,'nts-gate/target');
  writeFileSync(join(tree,'Cargo.toml'),MANIFEST);
  const dev=profile(target,'nts-dev',tree);profile(target,'debug');
  writeFileSync(join(dev,'.nts-complete.json'),'{broken');
  const result=count(input(t,{cache}),TARGET_KEEP);
  assert.ok(!result.red.some(line=>line.includes('obsolete-profile')),result.red.join('\n'));
  assert.ok(result.notes.some(line=>line.startsWith('~/.cache/nts-gate/target: corrupt completion marker; its profiles are protected: ')),result.notes.join('\n'));
  rmSync(join(target,'debug'),{recursive:true});completeBuild(tree,'nts-dev',dev);rmSync(join(tree,'Cargo.toml'));
  const rows=targetInventory(cache,TARGET_KEEP).find(row=>row.target===target);
  assert.ok(rows&&'profiles' in rows,JSON.stringify(rows));
  assert.deepEqual(rows.profiles.map(row=>[row.profile,row.state,row.reason]),[['nts-dev','unknown',"its tree's build generation is unknown"]]);
});

test('keep.json declares targets only on a top-level rule, inside its folder, and never on a pool',t=>{
  const root=rootFixture(t),bad=join(root,'bad.json');
  for(const [rules,message] of [
    [{'nts-x':{kind:'kept',why:'w',targets:{'../target':'tree'}}},/both must be relative paths inside its folder/],
    [{'nts-x':{kind:'kept',why:'w',targets:{target:'/tree'}}},/both must be relative paths inside its folder/],
    [{'nts-x':{kind:'kept',why:'w',targets:['target']}},/not a map of target to tree/],
    [{'nts-x':{kind:'pool',why:'w',targets:{target:'tree'}}},/whose kind declares each slot's target/],
    [{'nts-x':{kind:'folders',why:'w',folders:{y:{kind:'kept',why:'z',targets:{target:'tree'}}}}},/nts-x\/y declares targets; only a top-level rule does/],
  ] as const){writeFileSync(bad,JSON.stringify(rules));assert.throws(()=>readKeep(bad),message);}
});

test("keep.json declares every cargo target the services' layouts, pin.ts and pinned.sh build into, with the tree that builds it",()=>{
  const cache='/fixture/.cache',declared=new Map(declaredTargets(cache,readKeep()).map(row=>[row.target,row.tree]));
  const landing=landingLayout(join(cache,'nts-landing')),full=fullCheckLayout(cache);
  const expected:[string,string][]=[[landing.target,landing.tree],[join(landing.tree,'target'),landing.tree],
    [full.target,full.tree],[join(full.tree,'target'),full.tree],[full.benchTarget,full.bench],[join(full.bench,'target'),full.bench],
    ...Object.values(full.records).map(tree=>[join(tree,'target'),tree] as [string,string]),
    [join(cache,'nts-pins/target'),join(cache,'nts-pins/tree')],[join(cache,'nts-gate/target'),join(cache,'nts-gate/tree')]];
  for(const [target,tree] of expected)assert.equal(declared.get(target),tree,target);
  // The writers still spell the pin and hand-gate paths this way.
  const repo=fileURLToPath(new URL('../..',import.meta.url)),pin=readFileSync(join(repo,'tooling/conformance/pin.ts'),'utf8'),pinned=readFileSync(join(repo,'tooling/gate/pinned.sh'),'utf8');
  for(const spelling of ['const TREE = join(PINS, "tree");','const TARGET = join(PINS, "target");'])assert.ok(pin.includes(spelling),spelling);
  const lock=readFileSync(new URL('../conformance/pin-lock.ts',import.meta.url),'utf8');
  for(const spelling of ['join(homedir(), ".cache/nts-pins")','const LOCK = join(PINS, "build.lock");'])assert.ok(lock.includes(spelling),spelling);
  for(const spelling of ['tree=${NTS_GATE_TREE:-$HOME/.cache/nts-gate/tree}','target=${NTS_GATE_TARGET:-$HOME/.cache/nts-gate/target}'])assert.ok(pinned.includes(spelling),spelling);
});

test('scratch declarations name the owner roots and bound the legacy migration',()=>{
  const policy=readKeep()['nts-pool']!;
  assert.deepEqual(policy.targetScratch,{'test-scratch':'compiler/test-support/scratch.rs',interop:'tests/interop/c-from-ts/build.sh'});
  assert.ok(policy.legacyTargetScratch?.includes('accumulator-tests'));
  assert.ok(!policy.legacyTargetScratch?.includes('unowned-scratch'));
  assert.ok(!policy.legacyTargetScratch?.includes('tmp'),'Cargo metadata is not legacy scratch');
});


test('the interop scratch declaration names the hand-run build default',()=>{
  const writer=new URL('../../tests/interop/c-from-ts/build.sh',import.meta.url);
  const outputs=Object.entries(readKeep()['nts-pool']!.targetScratch??{});
  const entry=outputs.find(([,path])=>fileURLToPath(writer)===fileURLToPath(new URL('../../'+path,import.meta.url)));
  assert.ok(entry,'the hand-run build must have a declared scratch root');
  assert.ok(readFileSync(writer,'utf8').includes('out=${1:-"$root/target/'+entry[0]+'/c-from-ts"}'));
});


test('pin target declarations bind the writer mutex to its production owner',()=>{
  const pins=declaredTargets('/private/cache',{'nts-pins':readKeep()['nts-pins']!});
  assert.deepEqual(pins,[{target:'/private/cache/nts-pins/target',tree:'/private/cache/nts-pins/tree',lock:{path:'/private/cache/nts-pins/build.lock',owner:'tooling/conformance/pin-lock.ts'}}]);
});

// A stopped test's scratch with a mode-000 directory (#1631): the count names
// the closed folder, keeps counting, and its own sweep reopens and removes it.
// A ctime cannot be set back, so each count's time is taken from the closed
// folder's own ctime: three days after it, or the moment it was closed.
function closedLeftover(cache: string, name: string, closed = true): string {
  const run = join(cache, "nts-messages", name), dir = join(run, "tmp/unreadable");
  mkdirSync(dir, { recursive: true }); writeFileSync(join(dir, "input.ts"), "inaccessible");
  if (closed) chmodSync(dir, 0);
  return run;
}
const modeOf = (path: string) => lstatSync(path).mode & 0o777;
const closedAt = (path: string) => lstatSync(path).ctimeMs;

test("an aged leftover with a closed folder is one named line, still counted, and the sweep reopens and removes it; a readable one is the control", t => {
  const cache = cacheFixture(t), outside = testScratch(t, "closed-outside");
  const closedRun = closedLeftover(cache, "closed-run"), readableRun = closedLeftover(cache, "readable-run", false);
  // Counterexample: a link inside the closed folder to a closed folder outside the root.
  const target = join(outside, "target"); mkdirSync(target); writeFileSync(join(target, "kept"), "outside");
  chmodSync(join(closedRun, "tmp/unreadable"), 0o700); symlinkSync(target, join(closedRun, "tmp/unreadable/link"));
  // The outside scratch's own removal reopens the target if an assertion fails first.
  chmodSync(join(closedRun, "tmp/unreadable"), 0); chmodSync(target, 0);
  const later = closedAt(join(closedRun, "tmp/unreadable")) + 3 * DAY;
  const result = count(input(t, { cache, now: later }), KEEP);
  assert.notEqual(result.verdict, "INSTRUMENT");
  const named = result.red.filter(line => line.includes("closed to their owner"));
  assert.deepEqual(named, ["~/.cache/nts-messages/closed-run: 1 folder(s) closed to their owner (~/.cache/nts-messages/closed-run/tmp/unreadable); the sweep makes them removable"]);
  const rows = result.removable.filter(one => one.path === closedRun || one.path === readableRun);
  assert.deepEqual(rows.map(one => one.path).sort(), [closedRun, readableRun].sort(), "both are removable");
  const swept = sweep(rows, cache, CLOCK);
  assert.ok(swept.some(line => line.startsWith("swept ~/.cache/nts-messages/closed-run: ") && line.endsWith("; made removable: ~/.cache/nts-messages/closed-run/tmp/unreadable")), swept.join("\n"));
  assert.ok(swept.some(line => /^swept ~\/\.cache\/nts-messages\/readable-run: left by tooling\/messages\.ts [0-9.]+ days ago$/.test(line)), swept.join("\n"));
  assert.equal(existsSync(closedRun), false); assert.equal(existsSync(readableRun), false);
  assert.equal(modeOf(target), 0, "the sweep never reopens what a link points to");
  chmodSync(target, 0o700); assert.equal(readFileSync(join(target, "kept"), "utf8"), "outside");
  const recount = count(input(t, { cache, now: later }), KEEP);
  assert.deepEqual(recount.red.filter(line => line.includes("closed-run") || line.includes("readable-run")), []);
});

test("a closed folder younger than its kind's age, or closed within it, is neither removable nor reopened", t => {
  const cache = cacheFixture(t);
  const young = closedLeftover(cache, "young-run");
  // Aged by its own times, but its mode was removed today: a run may still hold it.
  const recent = closedLeftover(cache, "recently-closed"), old = new Date(closedAt(join(young, "tmp/unreadable")) - 3 * DAY);
  for (const path of [join(recent, "tmp/unreadable"), join(recent, "tmp"), recent]) utimesSync(path, old, old);
  const now = closedAt(join(recent, "tmp/unreadable"));
  const result = count(input(t, { cache, now }), KEEP);
  assert.notEqual(result.verdict, "INSTRUMENT");
  assert.deepEqual(result.removable.filter(one => one.path === young || one.path === recent), []);
  assert.equal(modeOf(join(young, "tmp/unreadable")), 0); assert.equal(modeOf(join(recent, "tmp/unreadable")), 0);
  assert.ok(result.red.some(line => line.includes("nts-messages: ") && line.includes("recently-closed")), "the aged one is still a leftover line");
});

test("a sweep that cannot reopen a closed folder keeps it by name, and the recount names it again", t => {
  const cache = cacheFixture(t), run = closedLeftover(cache, "unopenable-run"), later = closedAt(join(run, "tmp/unreadable")) + 3 * DAY;
  const rows = count(input(t, { cache, now: later }), KEEP).removable.filter(one => one.path === run);
  assert.equal(rows.length, 1);
  const refused = (path: string) => makeRemovable(path, () => { throw Object.assign(new Error("EPERM: operation not permitted, chmod"), { code: "EPERM" }); });
  assert.deepEqual(sweep(rows, cache, CLOCK, undefined, refused), ["kept ~/.cache/nts-messages/unopenable-run: EPERM: operation not permitted, chmod"]);
  assert.equal(modeOf(join(run, "tmp/unreadable")), 0);
  const recount = count(input(t, { cache, now: later }), KEEP);
  assert.notEqual(recount.verdict, "INSTRUMENT");
  assert.ok(recount.red.some(line => line.startsWith("~/.cache/nts-messages/unopenable-run: 1 folder(s) closed to their owner")), recount.red.join("\n"));
});

test("a walk without a closed-folder collector names the closed folder it cannot read", t => {
  const cache = cacheFixture(t), run = closedLeftover(cache, "named-run");
  assert.throws(() => settled(run, closedAt(join(run, "tmp/unreadable")) + DAY), (error: unknown) =>
    error instanceof UnreadableEntry && error.path === join(run, "tmp/unreadable") && /a folder closed to its owner: .*tmp\/unreadable \(EACCES\)/.test(error.message));
});

// ---------------------------------------------------------------------------
// Agents' pins (agent-pins.ts): removed three days after their last use when
// nothing cites them; every citation source, held pin, live use and unreadable
// record keeps them.
// ---------------------------------------------------------------------------
const PIN_SHA = "4c1a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c", PIN = PIN_SHA.slice(0, 12);
/** An agent's pin as pin.ts publishes it, every entry `ageMs` old by the fixture's clock. */
function agentPin(cache: string, ageMs: number, { sha = PIN_SHA, name = sha.slice(0, 12), provenance }: { sha?: string; name?: string; provenance?: string | null } = {}): string {
  const dir = join(cache, "nts-pins", name), when = new Date(NOW - ageMs);
  mkdirSync(dir, { recursive: true });
  writeFileSync(join(dir, "nts"), "a native compiler");
  if (provenance !== null) writeFileSync(join(dir, "provenance.json"), provenance ?? JSON.stringify({ sha, applied: null, binary_sha256: createHash("sha256").update("a native compiler").digest("hex") }));
  for (const file of ["nts", "provenance.json"]) if (existsSync(join(dir, file))) utimesSync(join(dir, file), when, when);
  utimesSync(dir, when, when);
  return dir;
}
/** Observations that find nothing anywhere, overridden by each control. */
const quiet = (over: Partial<AgentPinObservations> = {}): AgentPinObservations => ({
  main: () => new Map(), branches: () => new Map(), files: () => ({ complete: true, cited: new Map() }),
  refs: () => ({ main: MAIN, verified: VERIFIED, held: [] }), uses: () => new Map(), assertUnused: () => {}, ...over });
const texts = (...rows: OpenIssueText[]) => () => rows;
const pinInput = (t: TestContext, cache: string, over: Partial<CountInput> = {}) =>
  input(t, { cache, agentPins: quiet(), readOpenIssues: texts({ number: 512, text: "an open task" }), ...over });
const pinLine = (result: ReturnType<typeof count>, name = PIN) => result.red.find(line => line.startsWith(`~/.cache/nts-pins/${name}: `)) ?? "";
const removes = (result: ReturnType<typeof count>, name = PIN) => result.removable.some(one => one.path.endsWith(`/nts-pins/${name}`));
const OLD = 3 * DAY + 1;

/** GitHub's open issues as gh answers: issue 512's body names nothing, a comment may name the pin. */
const ghIssues = (comment: string) => () => readOpenIssueTexts(() => JSON.stringify({ data: { repository: { issues: {
  pageInfo: { hasNextPage: false, endCursor: null },
  nodes: [{ number: 512, body: "a body that names no pin", comments: { pageInfo: { hasNextPage: false, endCursor: null }, nodes: [{ body: "first comment" }, { body: comment }] } }],
} } } }));

test("counterexample: an agent's pin cited only in an open issue's comment stays; uncited, it is removed", t => {
  const cache = cacheFixture(t);
  agentPin(cache, 4 * DAY);
  const cited = count(pinInput(t, cache, { readOpenIssues: ghIssues(`control: NTS_BIN=~/.cache/nts-pins/${PIN}/nts`) }), KEEP);
  assert.equal(removes(cited), false);
  assert.match(pinLine(cited), /kept: cited by open issue #512$/);
  const uncited = count(pinInput(t, cache, { readOpenIssues: ghIssues("a comment that names no pin") }), KEEP);
  assert.equal(removes(uncited), true);
  assert.match(pinLine(uncited), /the sweep removes it$/);
  assert.deepEqual(sweep(uncited.removable.filter(one => one.path.endsWith(PIN)), cache, CLOCK).map(line => line.replace(/ \([0-9.]+ MiB\)/, "")),
    [`swept ~/.cache/nts-pins/${PIN}: an agent's pin, unchanged and unused for 3 days, cited by no open issue, file on main, open issue's branch or scratch, or run; at removal: uncited, unused and unchanged; neither main's, verified's nor held`]);
  assert.equal(existsSync(join(cache, "nts-pins", PIN)), false);
});

test("an agent's pin goes only past three days, by its folder and everything inside it", t => {
  const cache = cacheFixture(t);
  agentPin(cache, 3 * DAY - 1, { sha: "1".repeat(40) });
  agentPin(cache, 3 * DAY, { sha: "2".repeat(40) });
  agentPin(cache, OLD, { sha: "3".repeat(40) });
  const inner = agentPin(cache, OLD, { sha: "4".repeat(40) });
  utimesSync(join(inner, "nts"), new Date(NOW - 3 * DAY + 1), new Date(NOW - 3 * DAY + 1));
  const result = count(pinInput(t, cache), KEEP);
  assert.deepEqual(["1", "2", "3", "4"].map(c => removes(result, c.repeat(12))), [false, false, true, false]);
  assert.match(pinLine(result, "1".repeat(12)), /kept: used or built within 3 days$/);
  assert.match(pinLine(result, "4".repeat(12)), /kept: an entry changed within 3 days$/);
});

test("pin.ts's use stamp counts: a four-day-old pin handed out today stays", t => {
  const cache = cacheFixture(t), dir = agentPin(cache, 4 * DAY);
  assert.equal(removes(count(pinInput(t, cache), KEEP)), true);
  assert.equal(reuse(join(dir, "nts"), PIN_SHA, new Date(NOW - 60_000)), true);
  const result = count(pinInput(t, cache), KEEP);
  assert.equal(removes(result), false);
  assert.match(pinLine(result), /kept: used or built within 3 days$/);
  // A pin whose bytes changed is not handed out, and not stamped.
  writeFileSync(join(dir, "nts"), "other bytes");
  assert.equal(reuse(join(dir, "nts"), PIN_SHA, new Date(NOW)), false);
});

test("each citation source keeps an agent's pin by its sha12, and only its own", t => {
  const cache = cacheFixture(t), at = (sha12: string) => (set: ReadonlySet<string>) => new Map(set.has(sha12) ? [[sha12, `found ${sha12}`]] : []);
  const shas = { main: "5".repeat(40), branches: "6".repeat(40), files: "8".repeat(40), issue: "9".repeat(40), none: "0".repeat(40) };
  for (const sha of Object.values(shas)) agentPin(cache, 4 * DAY, { sha });
  const sha12 = (sha: string) => sha.slice(0, 12);
  const result = count(pinInput(t, cache, {
    readOpenIssues: texts({ number: 512, text: `see ${shas.issue}` }),
    agentPins: quiet({ main: at(sha12(shas.main)), branches: (_, set) => at(sha12(shas.branches))(set),
      files: () => ({ complete: true, cited: new Map([[sha12(shas.files), "found in scratch"]]) }) }),
  }), KEEP);
  assert.deepEqual(Object.entries(shas).filter(([, sha]) => removes(result, sha12(sha))).map(([source]) => source), ["none"]);
  assert.match(pinLine(result, sha12(shas.issue)), /kept: cited by open issue #512$/);
  assert.match(pinLine(result, sha12(shas.files)), /kept: found in scratch$/);
  // A hex run that only contains the sha12 does not name it.
  const embedded = count(pinInput(t, cache, { readOpenIssues: texts({ number: 512, text: `sha256 ab${sha12(shas.none)}` }) }), KEEP);
  assert.equal(removes(embedded, sha12(shas.none)), true);
});

test("main, an open issue's branch, its own commits and its changed files cite pins through Git", t => {
  const repo = scratchRepo(t, "agent-pins"), cache = cacheFixture(t);
  const onMain = "a1".repeat(20), onBranch = "b2".repeat(20), merged = "c3".repeat(20), closedBranch = "d4".repeat(20);
  repo.commit({ "docs/records/proof.md": `control pin ~/.cache/nts-pins/${onMain.slice(0, 12)}/nts\n` }, "a record on main");
  repo.git(["checkout", "-q", "-b", "512-open-task"]);
  const own = repo.commit({ "notes.md": `compared with ${onBranch.slice(0, 12)}\n` }, "an open task's work");
  repo.git(["checkout", "-q", "-b", "513-closed-task", "main"]);
  repo.commit({ "notes.md": `compared with ${closedBranch.slice(0, 12)}\n` }, "a closed task's work");
  repo.git(["checkout", "-q", "main"]);
  repo.git(["merge", "-q", "--no-ff", "-m", "merged", "512-open-task"]);
  repo.git(["checkout", "-q", "-b", "512-open-task-2"]);
  const live = liveAgentPins(repo.root, cache, () => []);
  const sha12s = new Set([onMain, onBranch, merged, closedBranch, own].map(sha => sha.slice(0, 12)));
  assert.deepEqual([...live.main(sha12s)], [[onMain.slice(0, 12), "cited on main by docs/records/proof.md"], [onBranch.slice(0, 12), "cited on main by notes.md"]]);
  // A branch's own commits and changed files: 512 is open, 513 is not; 512's merged branch owns nothing now.
  repo.git(["checkout", "-q", "512-open-task-2"]);
  const wip = repo.commit({ "wip.md": `pin ${merged}\n` }, "more work");
  const branches = live.branches([512], new Set([...sha12s, wip.slice(0, 12)]));
  assert.deepEqual([...branches].sort(), [
    [merged.slice(0, 12), "cited by branch 512-open-task-2 of open issue #512 in wip.md"],
    [wip.slice(0, 12), "a commit of branch 512-open-task-2 of open issue #512"],
  ].sort());
});

test("a gate run's summary keeps the pin it ran while the run exists", t => {
  const cache = cacheFixture(t), index = join(cache, "nts-full-check/pin-citations.json");
  agentPin(cache, 4 * DAY);
  const run = join(cache, "nts-gate/runs/20261101T000000-1");
  mkdirSync(run, { recursive: true });
  writeFileSync(join(run, "summary.json"), JSON.stringify({ identities: { commit: PIN_SHA, nts: { path: join(cache, "nts-pins", PIN, "nts") } } }));
  writeFileSync(join(run, "gate.log"), `NTS_BIN=${"e".repeat(12)}\n`); // logs are never read
  const pass = (commits: readonly string[], at = index) => citationIndexPass([], { cache, index: at, commits: () => new Set(commits), expired: () => false });
  const observe = quiet({ files: () => pass([PIN]) });
  const kept = count(pinInput(t, cache, { agentPins: observe }), KEEP);
  assert.match(pinLine(kept), /kept: cited by run summary ~\/\.cache\/nts-gate\/runs\/20261101T000000-1\/summary\.json$/);
  const logs = pass(["e".repeat(12)], join(cache, "nts-full-check/logs-control.json"));
  assert.ok(logs.complete);
  assert.equal(logs.cited.size, 0, "a run's logs are not read");
  rmSync(run, { recursive: true });
  assert.equal(removes(count(pinInput(t, cache, { agentPins: observe }), KEEP)), true);
});

test("open issues' scratch cites a pin by a file's text, a name or a link; a closed issue's does not", t => {
  const cache = cacheFixture(t), index = join(cache, "nts-full-check/pin-citations.json");
  const shas = ["1a", "2b", "3c", "4d"].map(two => two.repeat(20)), sha12s = shas.map(sha => sha.slice(0, 12));
  mkdirSync(join(cache, "nts-scratch/512/runs"), { recursive: true });
  mkdirSync(join(cache, "nts-scratch/513"), { recursive: true });
  writeFileSync(join(cache, "nts-scratch/512/runs/proof.sh"), `NTS_BIN=$HOME/.cache/nts-pins/${sha12s[0]}/nts node run.mjs\n`);
  writeFileSync(join(cache, `nts-scratch/512/runs/arm-${sha12s[1]}.json`), "{}");
  symlinkSync(join(cache, "nts-pins", sha12s[2]!, "nts"), join(cache, "nts-scratch/512/control"));
  writeFileSync(join(cache, "nts-scratch/513/proof.sh"), `NTS_BIN=${sha12s[3]}\n`);
  writeFileSync(join(cache, "nts-scratch/512/binary"), Buffer.concat([Buffer.from([0]), Buffer.from(sha12s[3]!)]));
  const pass = () => citationIndexPass([512], { cache, index, commits: () => new Set(sha12s), expired: () => false });
  const first = pass();
  assert.ok(first.complete);
  assert.deepEqual([...first.cited.keys()].filter(sha12 => sha12s.includes(sha12)).sort(), sha12s.slice(0, 3).sort());
  assert.equal(first.cited.get(sha12s[0]!), "cited in open issue scratch by ~/.cache/nts-scratch/512/runs/proof.sh");
});

test("a file's sha12s are read in chunks: a run cut by a chunk's end counts once, a long run costs one pass", t => {
  const cache = cacheFixture(t), file = join(cache, "nts-scratch/512/long.txt"), CHUNK = 1 << 22;
  mkdirSync(dirname(file), { recursive: true });
  writeFileSync(file, "z".repeat(CHUNK - 6) + "0123456789ab " + "f".repeat(2 * CHUNK + 3) + " x" + "1".repeat(11) + "\n" + "abcdefabcdef");
  assert.deepEqual([...fileMentions(file)!].sort(), ["0123456789ab", "abcdefabcdef", "ffffffffffff"]);
  writeFileSync(file, "q".repeat(CHUNK - 3) + "123456789abcdef0");
  assert.deepEqual([...fileMentions(file)!], ["123456789abc"]);
  writeFileSync(file, Buffer.concat([Buffer.from("text "), Buffer.from([0]), Buffer.from("0123456789ab")]));
  assert.equal(fileMentions(file), null, "a binary file is skipped");
});

test("the scratch index rereads only changed files, drops deleted ones after a complete walk, and a damaged index keeps every agent pin until it is rebuilt", t => {
  const cache = cacheFixture(t), index = join(cache, "nts-full-check/pin-citations.json"), notes = join(cache, "nts-scratch/512/notes.md");
  const [a, b] = ["5e".repeat(6), "6f".repeat(6)];
  mkdirSync(dirname(notes), { recursive: true });
  writeFileSync(notes, `pin ${a}\n`);
  writeFileSync(join(cache, "nts-scratch/512/kept.md"), "nothing\n");
  let expire = false;
  const reads: string[] = [];
  const pass = () => citationIndexPass([512], { cache, index, commits: () => new Set([a, b]), expired: () => expire,
    read: path => { reads.push(path.slice(cache.length + 1)); return fileMentions(path); } });
  const first = pass();
  assert.ok(first.complete);
  assert.deepEqual([...first.cited.keys()], [a]);
  assert.deepEqual(reads.splice(0).sort(), ["nts-scratch/512/kept.md", "nts-scratch/512/notes.md"]);
  // An unchanged file is not read again: it cites from its entry.
  const again = pass();
  assert.ok(again.complete);
  assert.deepEqual([[...again.cited.keys()], reads.splice(0)], [[a], []]);
  // The same size and mtime, other bytes: ctime moves, and the file is read again.
  const { mtime } = lstatSync(notes);
  writeFileSync(notes, `pin ${b}\n`);
  utimesSync(notes, mtime, mtime);
  const changed = pass();
  assert.ok(changed.complete);
  assert.deepEqual([[...changed.cited.keys()], reads.splice(0)], [[b], ["nts-scratch/512/notes.md"]]);
  // Deleted, its entry goes after a complete walk.
  rmSync(notes);
  const after = pass();
  assert.ok(after.complete);
  assert.deepEqual([...after.cited.keys()], []);
  assert.equal(Object.values((JSON.parse(readFileSync(index, "utf8")) as { entries: Record<string, unknown> }).entries).filter(Boolean).length, 0);
  // A damaged index is rebuilt from empty; a rebuild its deadline cuts short is no answer.
  agentPin(cache, 4 * DAY);
  for (const damage of ["{\"version\":1,\"entr", "{\"version\":99,\"entries\":{}}"]) {
    writeFileSync(index, damage);
    expire = true;
    const observe = quiet({ files: open => citationIndexPass(open, { cache, index, commits: () => new Set([a, b]), expired: () => expire }) });
    const result = count(pinInput(t, cache, { agentPins: observe }), KEEP);
    assert.equal(removes(result), false);
    assert.match(pinLine(result), /kept: open issues' scratch and runs' summaries not read whole \(index (unreadable|version 99 unknown), rebuilt from empty; its deadline came first; it goes on next pass\)$/);
    assert.ok(result.notes.some(line => line.startsWith("agent pins not judged")));
    expire = false;
    assert.equal(removes(count(pinInput(t, cache, { agentPins: observe }), KEEP)), true, "a complete rebuild answers");
  }
});

test("an unreadable file keeps every agent pin, and the walk still goes on past it", t => {
  const cache = cacheFixture(t), index = join(cache, "nts-full-check/pin-citations.json"), locked = join(cache, "nts-scratch/512/a-locked.md");
  const b = "6f".repeat(6);
  mkdirSync(dirname(locked), { recursive: true });
  writeFileSync(locked, "nothing\n");
  chmodSync(locked, 0);
  writeFileSync(join(cache, "nts-scratch/512/z.md"), `pin ${b}\n`);
  agentPin(cache, 4 * DAY);
  const reads: string[] = [];
  const pass = (open: readonly number[]) => citationIndexPass(open, { cache, index, commits: () => new Set([b]), expired: () => false,
    read: path => { reads.push(path.slice(cache.length + 1)); return fileMentions(path); } });
  const blocked = count(pinInput(t, cache, { agentPins: quiet({ files: pass }) }), KEEP);
  assert.equal(removes(blocked), false);
  assert.match(pinLine(blocked), /kept: open issues' scratch and runs' summaries not read whole \(index missing, rebuilt from empty; unreadable: ~\/\.cache\/nts-scratch\/512\/a-locked\.md \(EACCES\)\)$/);
  assert.deepEqual(reads.splice(0), ["nts-scratch/512/a-locked.md", "nts-scratch/512/z.md"], "the file after it is read");
  chmodSync(locked, 0o644);
  const readable = pass([512]);
  assert.ok(readable.complete);
  assert.deepEqual([[...readable.cited.keys()], reads.splice(0)], [[b], ["nts-scratch/512/a-locked.md"]]);
});

test("every unavailable source, live use, a held pin and an untrusted record keep agent pins", t => {
  const cache = cacheFixture(t);
  agentPin(cache, 4 * DAY);
  const failing = (what: string) => () => { throw Error(`${what} unreadable`); };
  for (const [over, why] of [
    [{ agentPins: quiet({ main: failing("main") }) }, /kept: citations unavailable \(main unreadable\)$/],
    [{ agentPins: quiet({ branches: failing("branches") }) }, /kept: citations unavailable \(branches unreadable\)$/],
    [{ agentPins: quiet({ files: failing("files") }) }, /kept: citations unavailable \(files unreadable\)$/],
    [{ agentPins: quiet({ files: () => ({ complete: false, why: "unreadable: x (EACCES)" }) }) }, /kept: open issues' scratch and runs' summaries not read whole \(unreadable: x \(EACCES\)\)$/],
    [{ readOpenIssues: failing("open issue texts") }, /kept: citations unavailable \(open issue texts unreadable\)$/],
    [{ issues: { error: "gh down" } }, /kept: open issues unavailable \(gh down\)$/],
    [{ agentPins: undefined }, /kept: agent pin observations unavailable$/],
    [{ agentPins: quiet({ uses: paths => new Map(paths.map(path => [path, "process 42 owns cwd in " + path])) }) }, /kept: process 42 owns cwd in \S+$/],
    [{ agentPins: quiet({ uses: failing("processes") }) }, /kept: live use unknown \(processes unreadable\)$/],
  ] as const) {
    const result = count(pinInput(t, cache, over as Partial<CountInput>), KEEP);
    assert.equal(removes(result), false, String(why));
    assert.match(pinLine(result), why);
  }
  // Held by a records run, main's or verified's: not an agent's leftover at all.
  for (const over of [{ held: [PIN] }, { main: PIN_SHA }, { verified: PIN_SHA }]) {
    const result = count(pinInput(t, cache, over), KEEP);
    assert.equal(pinLine(result), "");
    assert.equal(removes(result), false);
  }
  // Records it cannot trust: missing, unreadable, naming another commit. A folder that is no pin is only named.
  agentPin(cache, 4 * DAY, { sha: "e".repeat(40), provenance: null });
  agentPin(cache, 4 * DAY, { sha: "f".repeat(40), provenance: "{\"sha\":" });
  agentPin(cache, 4 * DAY, { name: "abababababab", sha: "cd".repeat(20) });
  agentPin(cache, 4 * DAY, { name: "not-a-pin" });
  const result = count(pinInput(t, cache), KEEP);
  assert.match(pinLine(result, "e".repeat(12)), /kept: provenance unreadable \(ENOENT\)$/);
  assert.match(pinLine(result, "f".repeat(12)), /kept: provenance unreadable \(SyntaxError|kept: provenance unreadable/);
  assert.match(pinLine(result, "abababababab"), /kept: provenance names commit cdcdcdcdcdcd, not its folder's$/);
  assert.match(pinLine(result, "not-a-pin"), /a pin main does not use \(it uses the pins of main and verified\)$/);
  assert.deepEqual(result.removable.filter(one => one.path.includes("nts-pins")).map(one => one.path.split("/").at(-1)), [PIN]);
});

test("live use, read once for every pin: a process's working directory or a unit's command keeps only its own pin", async t => {
  const cache = cacheFixture(t), [cwd, named, free] = ["1", "2", "3"].map(c => agentPin(cache, 4 * DAY, { sha: c.repeat(40) }));
  const tag = randomUUID().slice(0, 8), scope = `nts-count-agent-pin-${tag}.scope`, service = `nts-count-agent-pin-${tag}.service`;
  const ctl = (...args: string[]) => testUserManager("systemctl", args, { once: true });
  const inPin = startTestUnit(["--scope", "--collect", "--quiet", `--unit=${scope}`, "tail", "-f", "/dev/null"], { env: fixtureEnvironment(t), cwd: cwd! });
  t.after(async () => { ctl("stop", scope); await inPin.ended; });
  const byUnit = startTestUnit(["--collect", "--quiet", `--unit=${service}`, "sh", "-c", "exec tail -f /dev/null", `${named!}/nts`], { env: fixtureEnvironment(t) });
  t.after(async () => { ctl("stop", service); await byUnit.ended; });
  // The mount rule is assertUnusedFolder's own; a fixture's host observations need not know this folder's device.
  const noMount = () => undefined;
  // A process in the middle of its exec cannot be read for that moment, and liveUses fails closed on it.
  let uses = new Map<string, string>() as ReadonlyMap<string, string>;
  const observed = () => {
    try { uses = liveUses([cwd!, named!, free!], noMount); }
    catch (error) { if (String(error).includes("EACCES")) return false; throw error; }
    return uses.has(cwd!) && uses.has(named!);
  };
  await waitFor("the scope's process and the unit observed", observed, { stopped: inPin.stopped });
  const shown = JSON.stringify([...uses]);
  assert.match(uses.get(cwd!) ?? "", /^process \d+ owns cwd in /, shown);
  assert.match(uses.get(named!) ?? "", new RegExp(`^unit ${service} owns ExecStart argument `), shown);
  assert.equal(uses.has(free!), false, shown);
  assert.equal(liveUses([free!], path => `a mount at ${path}`).get(free!), `a mount at ${free!}`);
});

test("a staged pin goes like any agent's pin once past three days, never within a day", t => {
  const cache = cacheFixture(t);
  agentPin(cache, 12 * 3_600_000, { name: `${PIN}.partial-4242`, provenance: null });
  agentPin(cache, 4 * DAY, { name: `${"9".repeat(12)}+${"8".repeat(12)}.partial-17`, sha: "9".repeat(40), provenance: null });
  const result = count(pinInput(t, cache), KEEP);
  assert.equal(pinLine(result, `${PIN}.partial-4242`), "");
  assert.equal(removes(result, `${"9".repeat(12)}+${"8".repeat(12)}.partial-17`), true);
});

test("the sweep reads every guard again: a new comment, verified moving onto it, a records run or a replaced folder keeps it", t => {
  const cache = cacheFixture(t);
  const cases: [string, (state: { texts: OpenIssueText[]; refs: { main: string; verified: string; held: string[] } }) => void, RegExp][] = [
    ["comment", state => { state.texts.push({ number: 512, text: `now cited: ${PIN}` }); }, /cited by open issue #512/],
    ["verified", state => { state.refs.verified = PIN_SHA; }, /now the pin of main or verified/],
    ["held", state => { state.refs.held = [PIN]; }, /a records run holds it now/],
    // Moved aside, not removed: a removed folder's inode can be reused at once.
    ["replaced", () => { renameSync(join(cache, "nts-pins", PIN), join(cache, "nts-pins-moved-aside")); agentPin(cache, 4 * DAY); }, /folder changed since count/],
  ];
  for (const [, change, kept] of cases) {
    agentPin(cache, 4 * DAY);
    const state = { texts: [{ number: 512, text: "an open task" }] as OpenIssueText[], refs: { main: MAIN, verified: VERIFIED, held: [] as string[] } };
    const result = count(pinInput(t, cache, { readOpenIssues: () => [...state.texts], agentPins: quiet({ refs: () => state.refs }) }), KEEP);
    const rows = result.removable.filter(one => one.path.endsWith(PIN));
    assert.equal(rows.length, 1);
    change(state);
    const [line] = sweep(rows, cache, CLOCK);
    assert.match(line!, /^kept ~\/\.cache\/nts-pins\/4c1a2b3c4d5e: /);
    assert.match(line!, kept);
    assert.equal(existsSync(join(cache, "nts-pins", PIN)), true);
  }
});
