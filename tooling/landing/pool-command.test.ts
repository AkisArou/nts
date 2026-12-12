import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { delimiter, join } from "node:path";
import { test } from "node:test";
import { generatedJavaScript } from "../gate/generated-javascript.ts";
import { copyModuleClosure } from "../gate/module-closure-fixture.ts";
import { fixtureEnvironment } from "../gate/test-environment.ts";
import { ownMemory } from "../gate/test-memory.ts";
import { testScratch } from "../gate/test-scratch.ts";
import { startTestUnit, testUserManager } from "../gate/test-unit.ts";
import { waitFor } from "../gate/test-wait.ts";
import { toolingSliceArgs } from "../gate/tooling-slice.ts";
import type { statusJson } from "./pool.ts";
import { treeUsers } from "./tree-users.ts";

const poolEntry = "tooling/landing/pool.ts";
const head = "a".repeat(40);

for (const cancel of [false, true]) test(`pool status closes its Git children before ${cancel ? "cancelling" : "returning"}`, async t => {
  const root = testScratch(t, "pool-command");
  copyModuleClosure([poolEntry], root);
  const dir = join(root, "pool"), bin = join(root, "bin"), control = join(root, "control");
  const record = JSON.stringify(join(root,"tooling/gate/durable-record.ts"));
  mkdirSync(bin);
  mkdirSync(control);
  const trees = ["1", "2", "3", "4"].map(name => join(dir,name));
  for (const tree of trees) mkdirSync(join(tree,".git"),{recursive:true});
  const registrations = trees.map((tree,index) => `worktree ${tree}\0HEAD ${head}\0branch refs/heads/${1523 + index}\0\0`).join("");

  // All Git reads come from this fixture. The rev-list children hold the
  // actual working directories until explicitly released, even after SIGTERM.
  writeFileSync(join(bin,"git"), generatedJavaScript(`#!${process.execPath}
const {existsSync,watch}=require("node:fs");
const {basename,join}=require("node:path");
const {durableRecord}=require(${record});
const [guard,command,...args]=process.argv.slice(2);
if(guard!=="--no-optional-locks")throw Error("Git read must disable optional locks");
const control=${JSON.stringify(control)}, name=basename(process.cwd());
const publish=(marker,value)=>durableRecord(join(control,marker+"-"+name),value);
switch(command){
  case "rev-parse":
    console.log(args.includes("--git-common-dir")?${JSON.stringify(join(root,".git"))}:${JSON.stringify(head)});
    break;
  case "for-each-ref":break;
  case "worktree":process.stdout.write(${JSON.stringify(registrations)});break;
  case "reflog":console.log("HEAD@{1000}");break;
  case "rev-list":{
    let cancelled=false;
    process.on("SIGTERM",()=>{cancelled=true;publish("cancelled",true);});
    const release=join(control,"release");
    const watcher=watch(control,()=>{
      if(!existsSync(release))return;
      watcher.close();
      if(cancelled)process.exitCode=143;
      else console.log("0 0");
    });
    publish("ready",process.pid);
    break;
  }
  default:throw Error("unexpected Git request: "+command);
}
`),{mode:0o700});

  const ready = trees.map((_,index) => join(control,`ready-${index + 1}`));
  const report = join(control,"exit.json"), preload = join(root,"observe-exit.cjs");
  // Sample the owned children at the Node parent's actual exit. The unit
  // remains alive until its cgroup empties so systemd cannot hide an orphan.
  writeFileSync(preload, generatedJavaScript(`
const {existsSync,readFileSync}=require("node:fs");
const {durableRecord}=require(${record});
const {treeUsers}=require(${JSON.stringify(join(root,"tooling/landing/tree-users.ts"))});
process.once("exit",()=>{
  const pids=${JSON.stringify(ready)}.filter(path=>existsSync(path)).map(path=>JSON.parse(readFileSync(path,"utf8")));
  durableRecord(${JSON.stringify(report)},${JSON.stringify(trees)}.flatMap(tree=>treeUsers(tree,{pids})));
});
`));
  const owned = ownMemory(join(root,"host")), env = fixtureEnvironment(t,owned);
  const unit = "nts-pool-command-" + randomUUID();
  const {ended,stopped} = startTestUnit([
    ...toolingSliceArgs(env,"agent"),"--wait","--pipe","--collect","--unit="+unit,
    "-p","LimitCORE=0","-p","ExitType=cgroup","-p","TimeoutStopSec=5s","--working-directory="+root,
    "--setenv=PATH="+bin+delimiter+env.PATH,
    ...Object.entries(owned).map(([name,value]) => `--setenv=${name}=${value}`),
    "--", "taskset","-c","0-3,6-31",process.execPath,"--require",preload,join(root,poolEntry),
    "status","--json","--pool",dir,
  ],{env});
  const release = join(control,"release");
  try {
    await waitFor("all four pool Git reads to hold their tree",() => ready.every(existsSync),{stopped});
    const pids = ready.map(file => JSON.parse(readFileSync(file,"utf8")) as number);
    assert.deepEqual(trees.map(tree => treeUsers(tree,{pids}).map(user => user.pid)),pids.map(pid => [pid]));
    if (cancel) {
      const sent = testUserManager("systemctl",["kill","--kill-whom=main","--signal=SIGTERM",unit],{env});
      assert.equal(sent.status,0,sent.stderr);
      const cancelled = trees.map((_,index) => join(control,`cancelled-${index + 1}`));
      await waitFor("every Git read to receive SIGTERM",() => cancelled.every(existsSync),{stopped});
      assert.equal(existsSync(report),false,"the parent is still waiting for the children");
    }
    writeFileSync(release,"");
    const result = await ended;
    assert.equal(result.status,cancel ? 143 : 0,result.stdout+result.stderr);
    assert.deepEqual(JSON.parse(readFileSync(report,"utf8")),[],"no Git child outlived the parent");
    assert.deepEqual(trees.map(tree => treeUsers(tree,{pids})),[[],[],[],[]]);
    if (cancel) assert.equal(result.stdout,"");
    else {
      const status = JSON.parse(result.stdout) as ReturnType<typeof statusJson>;
      assert.equal(status.version,3);
      assert.deepEqual(status.trees.map(row => row.path),trees);
    }
  } finally {
    writeFileSync(release,"");
    testUserManager("systemctl",["stop",unit],{env});
    await ended;
  }
});
