// The git half of landing: rebase, fast-forward, push, branch deletion.
//
//   node --test tooling/landing/git.test.ts
import { test, type TestContext } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { advanceMain, changedPaths, deleteBranch, landingReplay, namingIssue, openPullBases, pushedMain, pushMain, rebaseOnto, worktrees, type Git } from "./git.ts";
import { scratchRepo } from "./scratch-repo.ts";
import {recordsMessage} from '../full-check/records.ts';
import {GENERATOR,recordPath,SCOPED_RECORD} from '../differential/oracle-record-paths.ts';

const DECISIONS_LOG = "docs/records/notebooks/decisions-log.md";
const JVM_VERIFY_LIST = "tooling/conformance/jvm-verify-programs.list";
const LEGACY_JVM_VERIFY_LIST = "tooling/conformance/jvm-verify-programs.ts";
const EXCEPTION_ROWS = {
  "tooling/conformance/integrity.known": [
    "tests/programs/first\ttop-level-cut\tmodule#init\tfirst reason\n",
    "tests/programs/second\ttop-level-cut\tmodule#init\tsecond reason\n",
    "tests/programs/third\ttop-level-cut\tmodule#init\tthird reason\n",
  ],
  "tooling/gate/example-refusals": ["first 1 first reason\n", "second 1 second reason\n", "third 1 third reason\n"],
} as const;
const ATTRIBUTES = readFileSync(new URL("../../.gitattributes", import.meta.url), "utf8");

test('oracle replay drops changed fixture, declaration and generator measurements, preserving other records and the base shard',t=>{
  const fixture='tests/programs/a [fixture]',source=`${fixture}/src/main.ts`,shard=recordPath(fixture);
  const edits:Readonly<Record<string,string|null>>[]=[
    {[source]:'export function work(n:number){return n;}\nexport function added(){return 2;}\n'},
    {[`${fixture}/src/main.domains.json`]:'{"version":1,"functions":{}}\n'},
    {[GENERATOR]:'new generator\n'},
    {[source]:null},
    {[source]:'changed\n',[shard]:'base owns this shard\n'},
  ];
  for(const edit of edits){
    const s=scratchRepo(t,'oracle-replay'),git:Git={root:s.root,env:s.env};
    const measured=s.commit({[source]:'export function work(n:number){return n;}\n',[GENERATOR]:'generator\n'},'measure here');
    s.git(['switch','-q','-c','records']);
    const records=s.commit({[shard]:'measured at A\n','results/other.tsv':'keep this\n'},recordsMessage({commit:measured,part:'core',main:measured,run:'/runs/core',attempt:1,output:''}));
    s.git(['switch','-q','main']);
    const base=s.commit(edit,'fixture changes before landing');
    const index=s.git(['write-tree']),status=s.git(['status','--porcelain']);
    const result=rebaseOnto(git,base,records);assert.ok('tip' in result,JSON.stringify(result));
    assert.deepEqual(result.leftPending,[fixture]);
    assert.equal(s.git(['show',`${result.tip}:results/other.tsv`]),'keep this');
    if(shard in edit)assert.equal(s.git(['show',`${result.tip}:${shard}`]),'base owns this shard');
    else assert.deepEqual(changedPaths(git,base,result.tip),['results/other.tsv']);
    assert.equal(s.git(['write-tree']),index,'the checkout index is unchanged');
    assert.equal(s.git(['status','--porcelain']),status,'the checkout files are unchanged');
  }
});

test('records provenance is checked even when the submission is already based on the landing base',t=>{
  const s=scratchRepo(t,'oracle-already-based'),git:Git={root:s.root,env:s.env},fixture='tests/programs/changed',shard=recordPath(fixture);
  const measured=s.commit({[`${fixture}/main.ts`]:'old\n'},'measured A');
  const base=s.commit({[`${fixture}/main.ts`]:'new\n'},'fixture B');
  const records=s.commit({[shard]:'old measurement\n'},recordsMessage({commit:measured,part:'core',main:base,run:'/runs/core',attempt:1,output:''}));
  assert.deepEqual(rebaseOnto(git,base,records),{tip:base,replayed:0,skipped:0,leftPending:[fixture],allOracleEditsDropped:true},'an all-stale submission has no empty commit');
});

test('a records replay is withdrawn when its surviving edit is already on main', t => {
  const s = scratchRepo(t, 'oracle-survivor-on-main');
  const git = {root: s.root, env: s.env};
  const fixture = 'tests/programs/changed', source = `${fixture}/main.ts`;
  const alreadyRecorded = {'results/other.tsv': 'fresh\n'};
  const measured = s.commit({[source]: 'old\n'}, 'A: measured fixture');
  s.git(['switch', '-qc', 'records']);
  const submission = s.commit({[recordPath(fixture)]: 'old measurement\n', ...alreadyRecorded},
    recordsMessage({commit: measured, part: 'core', main: measured, run: '/runs/core', attempt: 1, output: ''}));
  s.git(['switch', '-q', 'main']);
  const base = s.commit({[source]: 'new\n', ...alreadyRecorded}, 'B: changed fixture and recorded row');
  assert.deepEqual(landingReplay(git, base, submission, null, () => {}), {
    state: 'withdrawn',
    message: `withdrawn: nothing left after replay; left pending: ${fixture}`,
  });
  assert.equal(s.git(['rev-parse', 'main']), base);
});

test("landing holds an owned scoped revert when main changed its shard while it waited", t => {
  const s = scratchRepo(t, "scoped-records-replay"), git = {root: s.root, env: s.env};
  const shard = recordPath("tests/programs/changed");
  const before = "old row\nshared 1\nshared 2\nshared 3\nshared 4\nlast row\n";
  const after = before.replace("old row", "breaching row");
  s.commit({[shard]: before}, "before records");
  const culprit = s.commit({[shard]: after}, "records");
  s.git(["switch", "-qc", "inverse"]);
  const inverse = s.commit({[shard]: before}, `Scoped inverse\n\nThis reverts commit ${culprit}.\n\n${SCOPED_RECORD}${shard}`);
  s.git(["switch", "-q", "main"]);
  const moved = s.commit({"independent.txt": "another landing\n"}, "main advances");
  const updated = s.commit({[shard]: after.replace("last row", "newer edit")}, "main updates the same shard");
  assert.ok("tip" in rebaseOnto(git, updated, inverse), "a normal Git replay accepts the disjoint edit");
  s.git(["update-ref", `refs/full-check/reverts/${culprit.slice(0, 12)}`, inverse]);
  assert.ok("tip" in rebaseOnto(git, moved, inverse), "other paths can advance while the inverse waits");
  assert.deepEqual(rebaseOnto(git, updated, inverse), {conflict: inverse, files: [shard],
    reason: `holds its records revert because main changed ${shard}`});
});

test('only Records-measured-at enables oracle filtering; ordinary fixture and shard edits replay as written',t=>{
  const fixture='tests/programs/changed',source=`${fixture}/main.ts`,shard=recordPath(fixture);
  for(const provenance of ['records-like','ordinary','delete']){
    const s=scratchRepo(t,'oracle-recognition'),git:Git={root:s.root,env:s.env};
    const measured=s.commit({[source]:'old\n',...(provenance==='delete'?{[shard]:'old row\n'}:{})},'measured A');
    const subject=`records: the pending and accepted rows at ${measured.slice(0,12)}`;
    const message=provenance==='records-like'?`${subject}\n\nFull-check-run: /runs/core`:'ordinary fixture update';
    s.git(['switch','-q','-c','task']);
    const task=s.commit({[shard]:provenance==='delete'?null:'row written by task\n',...(provenance==='ordinary'?{[`${fixture}/extra.ts`]:'new export\n'}:{})},message);
    s.git(['switch','-q','main']);
    const base=s.commit({[source]:'main edits the source\n'},'B');
    const result=rebaseOnto(git,base,task);assert.ok('tip' in result,JSON.stringify(result));
    assert.equal(result.leftPending,undefined);
    assert.ok(changedPaths(git,base,result.tip).includes(shard),'the task shard edit or deletion survives');
    if(provenance!=='delete')assert.equal(s.git(['show',`${result.tip}:${shard}`]),'row written by task');
  }
});

function concurrentAppends(t: TestContext, union: boolean, path = DECISIONS_LOG) {
  const s = scratchRepo(t, "landing-appends"), git: Git = {root:s.root, env:s.env};
  const base = "# Decisions\n\n## Existing decision\n\nThe existing entry stays.\n";
  s.commit({".gitattributes":union?ATTRIBUTES:"", [path]:base}, "append policy and base");
  s.git(["switch", "-q", "-c", "second-task"]);
  const second = "\n## Second landing\n\nThe second task's decision.\n";
  const change = s.commit({[path]:base+second}, "second task");
  s.git(["switch", "-q", "main"]);
  const first = "\n## First landing\n\nThe first task's decision.\n";
  const main = s.commit({[path]:base+first}, "first task lands");
  return {s,git,base,first,second,main,change};
}

test("only the decisions log and JVM project list select Git's built-in union driver",t=>{
  const union = [DECISIONS_LOG, JVM_VERIFY_LIST];
  assert.equal(ATTRIBUTES, union.map(path => `${path} merge=union\n`).join(""));
  const s=scratchRepo(t,"landing-attributes");s.commit({".gitattributes":ATTRIBUTES},"merge policy");
  const ordinary = [...Object.keys(EXCEPTION_ROWS), "tooling/conformance/jvm-verifies.ts", "compiler/core/src/hir/mod.rs"];
  assert.equal(s.git(["check-attr","merge","--",...union,...ordinary]),
    [...union.map(path => `${path}: merge: union`), ...ordinary.map(path => `${path}: merge: unspecified`)].join("\n"));
});

test("moving the JVM verify list refuses a legacy row edit under either merge policy", t => {
  const s = scratchRepo(t, "jvm-list-cutover"), git = {root: s.root, env: s.env};
  const oldAttributes = ATTRIBUTES.replace(JVM_VERIFY_LIST, LEGACY_JVM_VERIFY_LIST);
  const legacy = (rows: string[]) => `export const JVM_VERIFY_PROGRAMS = [\n${rows.map(row => `  "${row}",\n`).join("")}];\n`;
  s.commit({".gitattributes": oldAttributes, [LEGACY_JVM_VERIFY_LIST]: legacy(["existing"])}, "legacy JVM verify list");
  s.git(["switch", "-q", "-c", "legacy-addition"]);
  const appended = s.commit({[LEGACY_JVM_VERIFY_LIST]: legacy(["existing", "new"])}, "append a legacy row");
  s.git(["switch", "-q", "main"]);
  const migrated = s.commit({
    ".gitattributes": ATTRIBUTES,
    [LEGACY_JVM_VERIFY_LIST]: null,
    [JVM_VERIFY_LIST]: "existing\n",
  }, "move JVM verify rows into data");
  assert.deepEqual(rebaseOnto(git, migrated, appended), {conflict: appended, files: [LEGACY_JVM_VERIFY_LIST]});
  s.git(["switch", "-q", "legacy-addition"]);
  assert.deepEqual(rebaseOnto(git, appended, migrated), {conflict: migrated, files: [LEGACY_JVM_VERIFY_LIST]});
});

for (const [path, [first, last, added]] of Object.entries(EXCEPTION_ROWS)) {
  for (const [edit, row] of [["delete", ""], ["reword", last.replace("second reason", "updated reason")]] as const) {
    test(`${path} refuses an append next to a landed ${edit}`, t => {
      const s = scratchRepo(t, "exception-edits"), git = {root: s.root, env: s.env};
      s.commit({".gitattributes": ATTRIBUTES, [path]: first + last}, "two exceptions");
      s.git(["switch", "-q", "-c", "append"]);
      const change = s.commit({[path]: first + last + added}, "append a third exception");
      s.git(["switch", "-q", "main"]);
      const main = s.commit({[path]: first + row}, `${edit} the last exception`);
      assert.deepEqual(rebaseOnto(git, main, change), {conflict: change, files: [path]});
      assert.equal(readFileSync(join(s.root, path), "utf8"), first + row);
    });
  }
}

test("landing replay keeps concurrent decisions-log appends in landing order",t=>{
  const {s,git,base,first,second,main,change}=concurrentAppends(t,true);
  const rebased=rebaseOnto(git,main,change);assert.ok("tip" in rebased,JSON.stringify(rebased));
  assert.equal(s.git(["rev-parse",rebased.tip+"^"]),main);
  assert.deepEqual(advanceMain(git,main,rebased.tip),{ok:true,via:s.root});
  const contents=readFileSync(join(s.root,DECISIONS_LOG),"utf8");
  // Union keeps the two entries in order and deduplicates their shared blank line.
  // An ATX heading still starts its own CommonMark section without that blank.
  assert.equal(contents,base+first+second.slice(1));
  assert.doesNotMatch(contents,/^<{7}|^={7}|^>{7}/m);
});

test("without the union attribute the same appends refuse a landing",t=>{
  const {git,main,change}=concurrentAppends(t,false);
  assert.deepEqual(rebaseOnto(git,main,change),{conflict:change,files:[DECISIONS_LOG]});
});

test("another document's concurrent appends still refuse a landing",t=>{
  const {git,main,change}=concurrentAppends(t,true,"docs/workflow.md");
  assert.deepEqual(rebaseOnto(git,main,change),{conflict:change,files:["docs/workflow.md"]});
});

test("a change is replayed onto the newest main, skipping what main already has", t => {
  const s = scratchRepo(t), git: Git = { root: s.root, env: s.env };
  const base = s.git(["rev-parse", "HEAD"]);
  s.git(["switch", "-q", "-c", "task"]);
  const fixture = s.commit({ "tests/a.txt": "fixture\n" }, "fixture");
  const fix = s.commit({ "src/fix.txt": "fix\n" }, "fix");
  s.git(["switch", "-q", "main"]);
  s.commit({ "docs/other.md": "another landing\n" }, "another landing");
  s.git(["cherry-pick", fixture]); // the fixture landed on its own, as a copy
  const main = s.git(["rev-parse", "HEAD"]);
  const rebased = rebaseOnto(git, main, fix);
  assert.ok("tip" in rebased, JSON.stringify(rebased));
  assert.equal(rebased.replayed, 1);
  assert.equal(rebased.skipped, 1);
  assert.equal(s.git(["rev-parse", `${rebased.tip}^`]), main);
  assert.equal(s.git(["log", "-1", "--format=%an %s", rebased.tip]), "Agent fix", "the author and message are the change's");
  assert.deepEqual(changedPaths(git, main, rebased.tip), ["src/fix.txt"]);
  assert.deepEqual(rebaseOnto(git, base, fix), { tip: fix, replayed: 0, skipped: 0 }, "already on main's line: nothing to replay");
});

test("a conflict refuses the change and names the files it conflicts in", t => {
  const s = scratchRepo(t), git: Git = { root: s.root, env: s.env };
  s.git(["switch", "-q", "-c", "task"]);
  const change = s.commit({ "docs/workflow.md": "the task's words\n", "src/new.txt": "new\n" }, "task");
  s.git(["switch", "-q", "main"]);
  const main = s.commit({ "docs/workflow.md": "main's words\n" }, "main moved");
  const rebased = rebaseOnto(git, main, change);
  assert.deepEqual(rebased, { conflict: change, files: ["docs/workflow.md"] });
});

test("a merge on the branch is refused: a task's branch is a line of commits", t => {
  const s = scratchRepo(t), git: Git = { root: s.root, env: s.env };
  s.git(["switch", "-q", "-c", "task"]);
  s.commit({ "a.txt": "a\n" }, "a");
  s.git(["switch", "-q", "-c", "side", "main"]);
  s.commit({ "b.txt": "b\n" }, "b");
  s.git(["switch", "-q", "task"]);
  s.git(["merge", "-q", "--no-ff", "-m", "merge side", "side"]);
  const tip = s.git(["rev-parse", "HEAD"]);
  s.git(["switch", "-q", "main"]);
  const main = s.commit({ "c.txt": "c\n" }, "c");
  const rebased = rebaseOnto(git, main, tip);
  assert.ok("conflict" in rebased && /merge/.test(rebased.reason ?? ""), JSON.stringify(rebased));
});

test("main moves only from the base it was checked on, and its checkout moves with it", t => {
  const s = scratchRepo(t), git: Git = { root: s.root, env: s.env };
  const base = s.git(["rev-parse", "HEAD"]);
  s.git(["switch", "-q", "-c", "task"]);
  const tip = s.commit({ "src/x.txt": "x\n" }, "x");
  s.git(["switch", "-q", "--detach", base]);
  s.git(["worktree", "add", "-q", join(s.dir, "main-tree"), "main"]); // main is checked out elsewhere
  assert.deepEqual(advanceMain(git, base, tip), { ok: true, via: join(s.dir, "main-tree") });
  assert.equal(readFileSync(join(s.dir, "main-tree/src/x.txt"), "utf8"), "x\n", "the checkout is at the new main");
  assert.deepEqual(advanceMain(git, base, tip), { ok: false, moved: tip }, "a stale base is a moved main");
  const later = s.commit({ "src/y.txt": "y\n" }, "y", join(s.dir, "main-tree"));
  writeFileSync(join(s.dir, "main-tree/src/y.txt"), "an uncommitted edit\n");
  s.git(["switch", "-q", "--detach", later]);
  const next = s.commit({ "src/y.txt": "y2\n" }, "y2");
  const blocked = advanceMain(git, later, next);
  assert.ok(!blocked.ok && "blocked" in blocked, JSON.stringify(blocked));
  assert.equal(s.git(["rev-parse", "main"]), later, "a refused fast-forward leaves main where it was");
  // With main checked out nowhere, the ref moves by compare-and-swap.
  s.git(["checkout", "-q", "--", "src/y.txt"], join(s.dir, "main-tree"));
  s.git(["switch", "-q", "--detach"], join(s.dir, "main-tree"));
  assert.deepEqual(advanceMain(git, later, next), { ok: true, via: "refs/heads/main" });
  assert.equal(s.git(["rev-parse", "main"]), next);
  assert.ok(worktrees(git).every(w => w.branch !== "main"));
});

test("main is pushed, never forced", t => {
  const s = scratchRepo(t), git: Git = { root: s.root, env: s.env };
  s.commit({ "src/a.txt": "a\n" }, "a");
  assert.equal(pushedMain(git, "origin"), false);
  assert.deepEqual(pushMain(git, "origin"), { ok: true });
  assert.equal(pushedMain(git, "origin"), true);
  // Someone pushed to origin directly: the push is rejected and says so.
  const other = join(s.dir, "other");
  s.git(["clone", "-q", s.origin, other], s.dir);
  s.commit({ "src/b.txt": "elsewhere\n" }, "elsewhere", other);
  s.git(["push", "-q", "origin", "main"], other);
  s.commit({ "src/c.txt": "here\n" }, "here");
  const pushed = pushMain(git, "origin");
  assert.ok(!pushed.ok && /rejected|fetch first|non-fast-forward/.test(pushed.reason), JSON.stringify(pushed));
});

test("a landed branch is deleted here and on origin, unless it holds more than landed", t => {
  const s = scratchRepo(t), git: Git = { root: s.root, env: s.env };
  s.git(["switch", "-q", "-c", "fix/a"]);
  const submitted = s.commit({ "src/a.txt": "a\n" }, "a");
  s.git(["push", "-q", "origin", "fix/a"]);
  s.git(["switch", "-q", "main"]);
  assert.deepEqual(deleteBranch(git, "fix/a", submitted, "origin"), [{ where: "local", state: "deleted" }, { where: "remote", state: "deleted" }]);
  assert.equal(s.git(["ls-remote", "--heads", "origin", "fix/a"]), "");
  assert.deepEqual(deleteBranch(git, "fix/a", submitted, "origin"), [{ where: "local", state: "absent" }, { where: "remote", state: "absent" }]);

  // Moved on after it was submitted: its new work stays, here and there.
  s.git(["switch", "-q", "-c", "fix/b"]);
  const b = s.commit({ "src/b.txt": "b\n" }, "b");
  s.commit({ "src/b.txt": "b, more\n" }, "b, more");
  s.git(["push", "-q", "origin", "fix/b"]);
  s.git(["switch", "-q", "main"]);
  const kept = deleteBranch(git, "fix/b", b, "origin");
  assert.deepEqual(kept.map(o => `${o.where} ${o.state}`), ["local kept", "remote kept"]);

  // Checked out in a tree: kept until the tree is freed.
  s.git(["switch", "-q", "-c", "fix/c"]);
  const c = s.commit({ "src/c.txt": "c\n" }, "c");
  const held = deleteBranch(git, "fix/c", c, null);
  assert.deepEqual(held, [{ where: "local", state: "kept", reason: `checked out in ${s.root}` }]);
  assert.throws(() => deleteBranch(git, "main", c, null), /not a task branch/);
});

test("a branch an open pull request is based on stays on the remote, and so does one when pull requests cannot be read", t => {
  const s = scratchRepo(t), git: Git = { root: s.root, env: s.env };
  s.git(["switch", "-q", "-c", "fix/base"]);
  const submitted = s.commit({ "src/base.txt": "base\n" }, "base");
  s.git(["push", "-q", "origin", "fix/base"]);
  s.git(["switch", "-q", "main"]);
  const stacked = deleteBranch(git, "fix/base", submitted, "origin", { read: new Map([["fix/base", [71, 72]], ["main", [9]]]) });
  assert.deepEqual(stacked, [{ where: "local", state: "deleted" }, { where: "remote", state: "kept", reason: "open pull request #71, #72 are based on it" }]);
  assert.notEqual(s.git(["ls-remote", "--heads", "origin", "fix/base"]), "", "deleting it would close #71 and #72");
  const unread = deleteBranch(git, "fix/base", submitted, "origin", { unreadable: "cannot list open pull requests: offline" });
  assert.deepEqual(unread.at(-1), { where: "remote", state: "kept", reason: "cannot list open pull requests: offline" });
  // A remote that is not on GitHub has no pull requests: the scratch origin is a bare directory.
  assert.deepEqual(openPullBases(git, "origin"), { read: new Map() });
  assert.deepEqual(deleteBranch(git, "fix/base", submitted, "origin").at(-1), { where: "remote", state: "deleted" });
});

test("a task's change names its issue in its last commit, keeping its tree, parents and author; one that names it already is kept", t => {
  const s = scratchRepo(t), git: Git = { root: s.root, env: s.env };
  const base = s.git(["rev-parse", "HEAD"]);
  s.git(["switch", "-q", "-c", "42-a-task"]);
  const first = s.commit({ "src/a.txt": "a\n" }, "the first half");
  const tip = s.commit({ "src/b.txt": "b\n" }, "the second half\n\nWhy it is.\n\nCo-Authored-By: Claude <noreply@example.invalid>");
  const named = namingIssue(git, base, tip, 42);
  assert.notEqual(named, tip);
  assert.equal(s.git(["log", "-1", "--format=%B", named]), "the second half\n\nWhy it is.\n\nFixes #42\n\nCo-Authored-By: Claude <noreply@example.invalid>");
  assert.equal(s.git(["rev-parse", `${named}^{tree}`]), s.git(["rev-parse", `${tip}^{tree}`]), "the same tree");
  assert.equal(s.git(["rev-parse", `${named}^`]), first, "the same parent: only the last commit changes");
  const format = "%an %ae %ad";
  assert.equal(s.git(["log", "-1", `--format=${format}`, "--date=raw", named]), s.git(["log", "-1", `--format=${format}`, "--date=raw", tip]), "the same author and date");
  assert.equal(s.git(["log", "-1", "--format=%cn", named]), "Landing");
  assert.equal(namingIssue(git, base, named, 42), named, "named once");
  const part = s.commit({ "src/c.txt": "c\n" }, "a slice\n\nPart of #43");
  assert.equal(namingIssue(git, base, part, 43), part, "a slice that leaves its task open lands as it is");
  assert.equal(namingIssue(git, first, part, 43), part, "named by any commit of the change");
  assert.match(s.git(["log", "-1", "--format=%B", namingIssue(git, named, part, 44)]), /^a slice\n\nPart of #43\n\nFixes #44$/, "another issue named is not this one");
});
