import { startTestUnit, testUserManager } from "../gate/test-unit.ts";
import {fixtureEnvironment} from "../gate/test-environment.ts";
// node --test tooling/full-check/count.test.ts
//
// The count step over a fixture plan.md, fixture branches and pull requests,
// fixture worktrees and a fixture ~/.cache, and its keep list against this
// tree: every tool it names still writes the folder it keeps.
import assert from "node:assert/strict";
import { existsSync, lstatSync, mkdirSync, mkdtempSync, rmSync, symlinkSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import {fileURLToPath} from 'node:url';
import { test, type TestContext } from "node:test";
import {CARGO_PROFILE_LOCKS,retainIncremental} from '../gate/incremental-retention.ts';
import { count, declaredTargets, targetInventory, poolWorktree, populated, parseWorktrees, planNames, readKeep, stopSlices, writerNames, type CountInput, type Keep, type Slice } from "./count.ts";
import { waitFor } from "../gate/test-wait.ts";
import { removeTestScratch, testScratch } from "../gate/test-scratch.ts";
import { bindsToProperties } from "../gate/scopes/bound-slice.ts";
import { randomUUID } from "node:crypto";
import { readFileSync } from "node:fs";
import { OWNER_MARK } from "../conformance/node-environment.ts";

import {CgroupObservations,CgroupDeparted,HostObservationError,type CgroupFiles} from '../gate/host-observations.ts';
import {DEBUG_PROFILE_REASON,DISK_TRASH} from '../gate/disk-reclamation.ts';
import {workerPresenceFile,writeWorkerPresence} from '../landing/pool-presence.ts';
import {completeBuild} from '../gate/build-completion.ts';
import {landingLayout} from '../landing/layout.ts';
import {layout as fullCheckLayout} from './layout.ts';
import {GateResource} from '../gate/gate-resource.ts';
import {scratchRepo} from '../landing/scratch-repo.ts';
import {prepareMeasurementCode} from './controller.ts';

const NOW = Date.parse("2026-11-06T12:00:00Z");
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

/** A keep list like keep.json's. */
const KEEP: Record<string, Keep> = {
  "nts-pool": { kind: "pool", why: "the pool" },
  "nts-landing": { kind: "kept", why: "the landing check's" },
  "nts-full-check": { kind: "kept", why: "the full check's" },
  "nts-pins": { kind: "aged", days: 14, why: "pins" },
  "nts-chromium-checkpoint1": { kind: "kept", why: "slow to rebuild" },
  "nts": { kind: "folders", why: "the tools' caches" },
  "nts/apple": { kind: "kept", why: "libuv" },
  "nts/node-deps": { kind: "kept", why: "archives" },
  "nts-gate": { kind: "folders", why: "the gate's" },
  "nts-gate/runs": { kind: "aged", days: 3, why: "logs" },
  "nts-gate/tree": { kind: "kept", why: "pinned.sh's tree" },
  "nts-messages": { kind: "aged", days: 14, why: "what stopped runs left" },
  ".": { kind: "aged", days: 14, match: "^nts-[0-9]", why: "issue scratch" },
};

function cacheFixture(t: TestContext): string {
  const cache = mkdtempSync(join(tmpdir(), "full-check-cache-"));
  t.after(() => removeTestScratch(cache));
  const folder = (path: string, ageDays = 0) => {
    const full = join(cache, path);
    mkdirSync(full, { recursive: true });
    const when = new Date(NOW - ageDays * DAY);
    utimesSync(full, when, when);
  };
  for (const path of ["nts-pool/1", "nts-pool/2", "nts-landing/tree", "nts-full-check/tree", "nts-pins/tree",
    "nts-chromium-checkpoint1", "nts/apple", "nts/node-deps", "not-nts-at-all", "ntsc-is-not-nts", "nts-1048-scratch"]) folder(path);
  folder("nts-gate/runs/last-week", 7);
  folder("nts-messages/run-stopped", 2);
  folder("nts-pool/scratch");
  folder("nts-pool/"+DISK_TRASH);
  writeWorkerPresence(join(cache,'nts-pool/1'),'compiler/a-task','attached',NOW);
  folder("nts-gate/tree");
  folder("nts/snapshots");
  folder("nts-tsrs2-review-r1");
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
  has(/^worktree \/home\/u\/Projects\/nts-lanes\/node \(node\/oracle-e039\): outside the pool \(pool\.ts status\), and docs\/plan\.md does not name it$/);
  lacks(/^worktree \S*nts-lanes\/chromium /); // named by the plan, kept with its paused task
  has(/^worktree .*nts-scratch\/review \(detached at cccccccccccc\): outside the pool/);
  has(/^worktree .*nts-pool\/1\/nested .*outside the pool/);
  has(/^worktree \/gone\/worktree .*its folder is gone/);
  for (const kept of ["/home/u/Projects/nts ", "nts-pool/1 ", "nts-landing/tree", "nts-full-check/tree", "nts-full-check/controller", "nts-pins/tree", "nts-gate/tree"]) lacks(new RegExp(`^worktree \\S*${kept.replaceAll("/", "\\/")}`));

  // Cache folders.
  has(/^~\/\.cache\/nts-tsrs2-review-r1: an nts folder no row of keep\.json names$/);
  has(/^~\/\.cache\/nts\/snapshots: an nts folder no row of keep\.json names$/);
  has(/^~\/\.cache\/nts-pool\/scratch: not a pool tree/);
  lacks(new RegExp(DISK_TRASH.replaceAll('.','\\.')));
  lacks(/not-nts-at-all|ntsc-is-not-nts|nts-land\.lock|nts-1048-scratch/);
  lacks(/^~\/\.cache\/(?:nts-(?:gate|messages|landing|full-check|pins|chromium-checkpoint1)|nts\/(?:apple|node-deps))/);
  has(/^~\/\.cache\/n<pid>: 2 folder\(s\), 2\.0 to 3\.0 days old \(n1a6c, n26d\), NODE_TEST_DIR roots left by tooling\/conformance\/node-environment\.ts; a runner removes its own$/);
  lacks(/^~\/\.cache\/(?:n2zz|nvim|node)\b/); // fresh, or another tool's
  assert.equal(red.length, 13, red.join("\n"));
});

test("a machine within the rules is green; one the count could not read is not", t => {
  const cache = mkdtempSync(join(tmpdir(), "full-check-cache-"));
  t.after(() => rmSync(cache, { recursive: true, force: true }));
  mkdirSync(join(cache, "nts-pool/1"), { recursive: true });
  const clean: Partial<CountInput> = {
    cache, local: ["main", "coordinator/pending-records"], remote: ["main", "verified"], pulls: [],
    worktrees: [{ path: "/home/u/Projects/nts", branch: "refs/heads/main" }, { path: join(cache, "nts-pool/1"), head: MAIN }],
  };
  assert.deepEqual(count(input(t, clean), KEEP), { verdict: "PASS", red: [], notes: [], stoppable: [] });
  const blind = count(input(t, { ...clean, remote: { error: "network unreachable" }, pulls: { error: "gh: not logged in" }, issues: { error: "gh: not logged in" } }), KEEP);
  assert.equal(blind.verdict, "INSTRUMENT");
  assert.deepEqual(blind.notes, [
    "not counted: GitHub's branches (network unreachable)",
    "not counted: GitHub's open pull requests (gh: not logged in), so no branch is named by one",
    "not counted: GitHub's open issues (gh: not logged in), so no branch is named by one",
  ]);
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
  assert.deepEqual(result.red, ["~/.cache/nts-still-here: an nts folder no row of keep.json names"]);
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
  assert.deepEqual(result, { verdict: "PASS", red: [], notes: [], stoppable: [] });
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
  // Bound to a live unit: it stops with that unit, not the count's.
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

test("the count stops an empty unbound slice by name, and keeps a populated one and one bound to a live unit", async t => {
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

test("keep.json is well formed, and a malformed row is refused by name", t => {
  const keep = readKeep(), bad = join(testScratch(t, "keep-rows"), "bad.json");
  for (const name of ["nts-pool", "nts-landing", "nts-full-check", "nts-pins", "nts-scratch", "nts-chromium-checkpoint1"]) assert.ok(keep[name], name);
  for (const [name, row, message] of [
    ["nts-x", { kind: "kept" }, /nts-x does not say why/],
    ["nts-x", { kind: "tidy", why: "z" }, /nts-x has an unknown kind tidy/],
    ["nts-x", { kind: "aged", why: "z" }, /has no whole number of days/],
    ["nts-x", { kind: "aged", why: "z", days: 14, names: "moon" }, /unknown source moon/],
    ["nts-x", { kind: "aged", why: "z", days: 14, reads: false }, /has reads false; it is true or absent/],
    ["../x", { kind: "aged", why: "z", days: 14 }, /not a path inside ~\/\.cache/],
    [".", { kind: "aged", why: "z", days: 14 }, /not a path inside ~\/\.cache/],
    ["nts-x", { kind: "kept", why: "w", targets: { "../target": "tree" } }, /both must be relative paths inside its folder/],
    ["nts-x", { kind: "kept", why: "w", targets: { target: "/tree" } }, /both must be relative paths inside its folder/],
    ["nts-x", { kind: "pool", why: "w", targets: { target: "tree" } }, /whose kind declares each slot's target/],
  ] as const) { writeFileSync(bad, JSON.stringify({ [name]: row })); assert.throws(() => readKeep(bad), message); }
});

test("every keep.json row that names a writer is still written by it", () => {
  const root = fileURLToPath(new URL("../..", import.meta.url));
  const stale = Object.entries(readKeep()).flatMap(([path, row]) => "writer" in row && row.writer && !writerNames(root, row.writer, path) ? [`${path}: ${row.writer}`] : []);
  assert.deepEqual(stale, [], "a row whose writer no longer names its folder names the folder's current writer, or goes");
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
  assert.deepEqual(policy.targetScratch,{'test-scratch':'compiler/test-support/scratch.rs',interop:'tests/interop/c-from-ts/build.sh',
    memory:'tooling/memory/run.sh',bench:'tooling/bench/src/cli.rs'});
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
