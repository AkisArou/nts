import {gitArguments} from "./git-arguments/main.ts";
import {fixtureEnvironment} from "./test-environment.ts";
import {test} from "node:test";
import assert from "node:assert/strict";
import {execFileSync} from "node:child_process";
import {mkdirSync,mkdtempSync,rmSync,symlinkSync,writeFileSync} from "node:fs";
import {join,resolve} from "node:path";
import {tmpdir} from "node:os";
import {fileURLToPath} from "node:url";
import {collectorArguments,collectToolingTests,discoverToolingTests,isToolingTest,toolingCollection,toolingTestInventory,validateToolingCoverage} from "./tooling-discovery.ts";

function fixture(t:{after:(fn:()=>void)=>void}):{root:string;file:(path:string)=>void} {
  const root=mkdtempSync(join(tmpdir(),"tooling-discovery-"));
  t.after(()=>rmSync(root,{recursive:true,force:true}));
  execFileSync("git",gitArguments(["init","--quiet",root]), {env:fixtureEnvironment(t)});
  return {root,file(path){mkdirSync(join(root,path,".."),{recursive:true});writeFileSync(join(root,path),"");}};
}
test("recursive discovery reaches omitted folders, nested tests, both suffixes and spaces",t=>{
  const {root,file}=fixture(t);
  const expected=["tooling/bench/a.test.ts","tooling/bootstrap/b.test.ts","tooling/conformance/web-platform/c.test.mjs","tooling/new folder/deeper/d.test.ts"].sort();
  for(const path of [...expected,"tooling/new folder/helper.ts","tooling/node_modules/ignored.test.ts","tooling/a/node_modules/also.test.mjs"])file(path);
  assert.deepEqual(collectToolingTests(root),expected);
  assert.deepEqual(toolingTestInventory(root),expected);
  validateToolingCoverage(toolingTestInventory(root),collectToolingTests(root));
  // The former fixed-folder mechanism omitted these entries altogether.
  const old=collectToolingTests(root).filter(path=>/^tooling\/(gate|inputs|census|apple)\/[^/]+$/.test(path));
  assert.throws(()=>validateToolingCoverage(toolingTestInventory(root),old),/not collected/);
});
test("Git inventory covers tracked, untracked and ignored tests without shell splitting",t=>{
  const {root,file}=fixture(t);
  file("tooling/tracked.test.ts");execFileSync("git",gitArguments(["add","tooling"]),{env:fixtureEnvironment(t),cwd:root});
  file("tooling/untracked.test.mjs");file("tooling/ignored/hidden.test.ts");
  writeFileSync(join(root,".gitignore"),"tooling/ignored/\n");
  assert.deepEqual(toolingTestInventory(root),["tooling/ignored/hidden.test.ts","tooling/tracked.test.ts","tooling/untracked.test.mjs"]);
  validateToolingCoverage(toolingTestInventory(root),collectToolingTests(root));
});
test("coverage refuses missing entries, stale entries, duplicates and empty populations",()=>{
  const path="tooling/bench/a.test.ts";
  assert.throws(()=>validateToolingCoverage([path],[]),/not collected/);
  assert.throws(()=>validateToolingCoverage([path],[path,path]),/more than once/);
  assert.throws(()=>validateToolingCoverage([path],["tooling/stale.test.ts"]),/stale or unknown/);
  assert.throws(()=>validateToolingCoverage([],[]),/empty/);
});
test("a symlink cannot silently replace a regular test entry",t=>{
  const {root,file}=fixture(t);file("tooling/original.ts");
  symlinkSync("original.ts",join(root,"tooling/linked.test.ts"));
  assert.throws(()=>collectToolingTests(root),/regular file/);
});
test("the actual tooling tree has no test outside collection",()=>{
  const root=resolve(fileURLToPath(new URL("../..",import.meta.url)));
  const result=discoverToolingTests(root);
  assert.ok(result.files.includes("tooling/gate/tooling-discovery.test.ts"));
  for(const path of ["tooling/bench/run-session.test.ts","tooling/bootstrap/typescript.test.ts","tooling/conformance/provider-family-paths.test.ts","tooling/conformance/web-platform/host-tests.test.ts"])
    assert.ok(result.files.includes(path),path);
  assert.equal(result.files.length,result.inventoryCount);
  assert.equal(isToolingTest("tooling/another/nested.test.mjs"),true);
});

test("a collection runs the listed entries, less the deferred, and refuses a path the step does not own",()=>{
  const selection={files:["tooling/a.test.ts","tooling/b.test.ts","tooling/c.test.ts"]};
  const present=new Set(["tooling/a.test.ts","tooling/b.test.ts","tooling/c.test.ts","tooling/helper.ts"]);
  const exists=(path:string)=>present.has(path);
  assert.deepEqual(toolingCollection(selection,[],[],exists),{run:["tooling/a.test.ts","tooling/b.test.ts","tooling/c.test.ts"],deferred:[],deleted:[]},"no list: every entry");
  assert.deepEqual(toolingCollection(selection,["tooling/b.test.ts","tooling/a.test.ts"],["tooling/b.test.ts"],exists),{run:["tooling/a.test.ts"],deferred:["tooling/b.test.ts"],deleted:[]});
  assert.deepEqual(toolingCollection(selection,[],["tooling/c.test.ts"],exists).deferred,["tooling/c.test.ts"],"the whole suite less the slow list");
  assert.deepEqual(toolingCollection(selection,["tooling/a.test.ts","tooling/gone.test.ts"],[],exists),{run:["tooling/a.test.ts"],deferred:[],deleted:["tooling/gone.test.ts"]},"a deleted entry is reported, not run");
  assert.throws(()=>toolingCollection(selection,["tooling/helper.ts"],[],exists),/listed path tooling\/helper\.ts is not a collected tooling test entry/);
  assert.throws(()=>toolingCollection(selection,[],["tooling/helper.ts"],exists),/deferred path/);
});

test("the collector's arguments: files, after an optional --defer list closed by --",()=>{
  assert.deepEqual(collectorArguments([]),{listed:[],deferred:[]});
  assert.deepEqual(collectorArguments(["tooling/a.test.ts"]),{listed:["tooling/a.test.ts"],deferred:[]});
  assert.deepEqual(collectorArguments(["--defer","tooling/s.test.ts","--","tooling/a.test.ts"]),{listed:["tooling/a.test.ts"],deferred:["tooling/s.test.ts"]});
  assert.throws(()=>collectorArguments(["--defer","tooling/s.test.ts"]),/ends with --/);
  assert.throws(()=>collectorArguments(["--all"]),/takes files, not --all/);
  assert.deepEqual(collectorArguments([],{NTS_TOOLING_FILES:"tooling/new folder/a.test.ts\ntooling/b.test.ts",NTS_TOOLING_DEFERRED:"tooling/s.test.ts"}),
    {listed:["tooling/new folder/a.test.ts","tooling/b.test.ts"],deferred:["tooling/s.test.ts"]},"a landing's lists, one path per line, spaces kept");
});
