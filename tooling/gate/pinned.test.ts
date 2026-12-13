import {gitArguments} from "./git-arguments/main.ts";
import {assignTestValues,fixtureEnvironment} from './test-environment.ts';
import { gateEnvironment, launcherPolicyNames } from "./canonical-environment.ts";
import { spawnTest, waitFor } from "./test-wait.ts";
import { copyModuleClosure } from "./module-closure-fixture.ts";
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { chmodSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import {pathToFileURL} from "node:url";
import {ownMemory,withoutHanded} from "./test-memory.ts";
import {lineView,readStarted} from "./live-admission.ts";
import {GateResource} from "./gate-resource.ts";
import { testScratch } from "./test-scratch.ts";
import {TEST_PROFILE_MANIFEST} from './test-profile.ts';
import {fixtureCargoEvidence} from './cargo-artifact-fixture.ts';

const script = readFileSync(new URL("./pinned.sh", import.meta.url), "utf8");

for (const refuses of [false, true]) for (const inherited of [false,true]) {
  test(`candidate owns input preparation${refuses ? " and its failure is preserved" : ""}${inherited ? " under the inherited tree lock" : ""}`, t => {
    const directory = testScratch(t, "pinned-candidate");
    const root = join(directory, "repo");
    const tree = join(directory, "gate-tree");
    mkdirSync(join(root, "tooling/gate"), { recursive: true });
    mkdirSync(join(root, "tooling/inputs"), { recursive: true });
    let env:NodeJS.ProcessEnv = Object.fromEntries(Object.entries(fixtureEnvironment(t)).filter(([key]) => !key.startsWith("GIT_") && !key.startsWith("NTS_") && !launcherPolicyNames({[key]:process.env[key]}).length));
    const observations=ownMemory(join(directory,'machine'));
    const owned={...observations,
      GIT_AUTHOR_NAME: "fixture", GIT_AUTHOR_EMAIL: "fixture@example.invalid",
      GIT_COMMITTER_NAME: "fixture", GIT_COMMITTER_EMAIL: "fixture@example.invalid",
      GIT_CONFIG_GLOBAL:'/dev/null',GIT_CONFIG_SYSTEM:'/dev/null',GIT_CONFIG_NOSYSTEM:'1',
      NTS_GATE_TREE: tree, NTS_GATE_TARGET: join(directory, "target"), NTS_GATE_SETUP_ONLY: "1",
      NTS_GATE_RUN_DIR: join(directory, "run"),
    };
    const git = (...args: string[]) => execFileSync("git", gitArguments(args), { cwd: root, env, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] }).trim();
    writeFileSync(join(root, "tooling/gate/pinned.sh"), script);
    copyModuleClosure(["tooling/gate/canonical-environment.ts", "tooling/inputs/linker.ts","tooling/gate/affinity/main.ts","tooling/gate/worktree-index.ts"], root);
    // Affinity is independently tested; this fixture isolates which commit
    // supplies preparation without depending on delegated host cpusets.
    writeFileSync(join(root, "tooling/gate/affinity/main.ts"), "");
    env=gateEnvironment(env,{run:join(directory,'launcher'),oracleRoot:root,owned}).env;
    writeFileSync(join(root, "tooling/inputs/link.sh"), 'printf owner > "' + join(directory, "marker") + '"\n');
    git("init", "-q");
    git("add", ".");
    git("commit", "-qm", "owner");
    const owner = git("rev-parse", "HEAD");
    writeFileSync(join(root, "tooling/inputs/link.sh"), 'test -z "${NTS_GATE_LOCK_FD:-}" || { echo "lock marker leaked into candidate tools" >&2; exit 24; }\n' + (refuses
      ? 'echo "candidate input is missing" >&2\nexit 23\n'
      : 'printf "%s" "$NTS_HOST_OBSERVATIONS" > "'+join(directory,'observations')+'"\nprintf candidate > "' + join(directory, "marker") + '"\n'));
    git("add", ".");
    git("commit", "-qm", "candidate");
    const candidate = git("rev-parse", "HEAD");
    git("checkout", "--detach", "-q", owner);
    const held=inherited ? GateResource.tryAcquire(`${tree}.lock`)! : null;
    const result = spawnTest("sh", [join(root, "tooling/gate/pinned.sh"), candidate], { cwd: root, env:{...env,...(held?{NTS_GATE_LOCK_FD:"8"}:{})}, encoding: "utf8",
      ...(held ? {stdio:held.stdio("pipe")} : {}) });
    held?.close();
    if (refuses) {
      assert.equal(result.status, 23, result.stdout + result.stderr);
      assert.match(result.stderr, /candidate input is missing/);
    } else {
      assert.equal(result.status, 0, result.stdout + result.stderr);
      assert.equal(readFileSync(join(directory, "marker"), "utf8"), "candidate");
      assert.equal(readFileSync(join(directory,'observations'),'utf8'),observations.NTS_HOST_OBSERVATIONS);
    }
  });
}

for (const outcome of [0,23,'missing receipt','oversized partial receipt'] as const) for(const docs of typeof outcome==='string'?[false]:[false,true])test(`pinned Cargo owns admission until ${outcome}, before the gate${docs?' including doctest preparation':''}`, async t => {
  const status=typeof outcome==='string'?2:outcome;
  const cargoStatus=typeof outcome==='string'?0:outcome;
  const directory = testScratch(t, "pinned-admission"), root = join(directory, "repo"), tree = join(directory, "tree");
  const target = join(directory, "target"), bin = join(directory, "bin");
  mkdirSync(join(root, "tooling/gate"), {recursive:true});mkdirSync(bin);
  copyModuleClosure(["tooling/gate/canonical-environment.ts", "tooling/gate/admit.ts", "tooling/inputs/linker.ts", "tooling/gate/build.ts","tooling/gate/doctest-preparation-receipt.ts","tooling/gate/affinity/main.ts","tooling/gate/worktree-index.ts"], root);
  writeFileSync(join(root,'Cargo.toml'),'[workspace]\n'+readFileSync(TEST_PROFILE_MANIFEST,'utf8').split(/(?=^\[)/m).find(part=>part.startsWith('[profile.nts-dev]')));
  writeFileSync(join(root,'Cargo.lock'),'# fixture lockfile\n');
  writeFileSync(join(root, "tooling/gate/pinned.sh"), script);
  writeFileSync(join(root,'tooling/gate/affinity/main.ts'),'');
  writeFileSync(join(root, "tooling/inputs/link.sh"), "exit 0\n");
  const owned = ownMemory(join(directory, "machine"));
  // Model the actual tooling parent even in a standalone focused invocation.
  const fixture=fixtureEnvironment(t);
  const parent=gateEnvironment(fixture,{run:join(directory,"parent"),owned:{NTS_GATE_STEP:"tooling"}});
  const env=withoutHanded(parent.env);
  assignTestValues(env,{NTS_GATE_STEP:undefined,NTS_GATE_STEP_ATTEMPT:undefined,NTS_GATE_STEP_RESULT:undefined,
    NTS_GATE_STEP_MEMORY_BYTES:undefined,NTS_GATE_CASE_COSTS_DIR:undefined});
  const git = (...args:string[]) => execFileSync("git", gitArguments(args), {cwd:root,env:fixture,encoding:"utf8"}).trim();
  const memory = pathToFileURL(join(tree, "tooling/gate/live-admission.ts")).href;
  const cargo = join(bin, "cargo");
  writeFileSync(cargo, `#!${process.execPath}
(async()=>{
  const assert=await import('node:assert/strict'),fs=await import('node:fs');
  const {readStarted}=await import(${JSON.stringify(memory)});
  ${fixtureCargoEvidence}
  const library=fixtureTarget('private','lib');
  const binaries=['nts','nts-bench'].map(name=>fixtureTarget(name,'bin'));
  if(process.argv[2]==='metadata'){fixtureMetadata([library,...binaries]);return;}
  const id=process.env.NTS_MACHINE_JOB,line=process.env.NTS_MEMORY_LEDGER;
  assert.ok(id,'Cargo preparation runs inside no started job');
  const entry=readStarted(line).find(row=>row.id===id);assert.ok(entry,'Cargo preparation job is not registered');
  assert.equal(process.env.CARGO_TARGET_DIR,${JSON.stringify(target)});
  if(process.argv.includes('--doc')){
    assert.equal(${docs},true,'unselected doctests were prepared');
    assert.deepEqual(process.argv.slice(-2),['--','--list']);
    fs.mkdirSync(${JSON.stringify(join(target,'nts-dev/deps'))},{recursive:true});
    const file=${JSON.stringify(join(target,'nts-dev/deps/private'))};
    fs.writeFileSync(file,'fixture artifact');
    fixtureArtifact(library,file);
    console.log(JSON.stringify({reason:'build-finished',success:true}));
    console.log('DOCTEST prerequisites prepared under '+id);return;
  }
  assert.ok(process.argv.includes('--message-format=json-render-diagnostics'));
  fs.writeSync(1,'BUILD '+JSON.stringify({id,owner:entry.owner.pid,cargo:process.pid})+'\\n');
  const release=Buffer.alloc(1);assert.equal(fs.readSync(0,release,0,1,null),1);
  if(${outcome==='oversized partial receipt'}){
    fs.writeSync(1,'{"padding":"');
    const megabyte=Buffer.alloc(1<<20,120);
    for(let i=0;i<65;i++)fs.writeSync(1,megabyte);
    fs.readSync(0,release,0,1,null);
    return;
  }
  if(${cargoStatus}===0){
    const directory=${JSON.stringify(join(target,'release'))};
    fs.mkdirSync(directory,{recursive:true});
    for(const name of ${JSON.stringify(outcome==='missing receipt'?['nts']:['nts','nts-bench'])}){
      const executable=directory+'/'+name;
      fs.writeFileSync(executable,'fixture executable');
      fs.writeFileSync(executable+'.d',executable+': '+process.cwd()+'/Cargo.lock\\n');
      fixtureArtifact(binaries.find(row=>row.name===name),executable,{executable});
    }
  }
  process.exitCode=${cargoStatus};
})().catch(error=>{console.error(error);process.exitCode=97;});
`);chmodSync(cargo,0o755);
  writeFileSync(join(root, "tooling/gate/all.sh"), `#!/bin/sh
node --input-type=module - <<'JS'
import assert from 'node:assert/strict';
import {readStarted} from './tooling/gate/live-admission.ts';
assert.equal(process.env.NTS_MACHINE_JOB,undefined,'the build job leaked into gate entry');
assert.deepEqual(readStarted(process.env.NTS_MEMORY_LEDGER),[],'a live build job survives gate entry');
console.log('GATE after build owner exited');
${docs?`const {assertDoctestPreparation}=await import('./tooling/gate/doctest-preparation-receipt.ts');assertDoctestPreparation({CARGO_TARGET_DIR:process.env.CARGO_TARGET_DIR,NTS_DOCTEST_PREPARATION:${JSON.stringify(join(directory,'run/doctest-build.json'))}});`:''}
JS
`);
  git("init","-q");git("add",".");git("commit","-qm","candidate");const candidate=git("rev-parse","HEAD");
  const planned = gateEnvironment(env, {run:join(directory,"run"),owned:{...owned,NTS_GATE_TREE:tree,NTS_GATE_TARGET:target,PATH:bin+":"+env.PATH}});
  const child=spawn("sh",[join(root,"tooling/gate/pinned.sh"),candidate,docs?'doctests':"compile-time"],{cwd:root,env:planned.env,stdio:["pipe","pipe","pipe"]});
  let stdout="",stderr="",closed=false;child.stdout.on("data",part=>stdout+=part);child.stderr.on("data",part=>stderr+=part);
  const done=new Promise<{status:number|null;signal:NodeJS.Signals|null}>((resolve,reject)=>{
    child.once("error",reject);child.once("close",(status,signal)=>{closed=true;resolve({status,signal});});
  });
  try{
    await waitFor("pinned Cargo admitted barrier",()=>/^BUILD (.*)$/m.test(stdout),{stopped:()=>closed?stdout+stderr:undefined});
    const row=JSON.parse(/^BUILD (.*)$/m.exec(stdout)![1]!) as {id:string;owner:number;cargo:number};
    assert.equal(readStarted(owned.NTS_MEMORY_LEDGER).find(entry=>entry.id===row.id)?.owner.pid,row.owner);
    assert.doesNotMatch(stdout,/GATE after build owner exited/);assert.equal(lineView(owned.NTS_MEMORY_LEDGER).started.length,1);
    if(outcome==='oversized partial receipt'){
      child.stdin.write('x');
      await waitFor('Cargo refuses the partial receipt before stdin closes',()=>closed);
      assert.match(stderr,/Cargo artifact receipt exceeds 64 MiB/);
    }else child.stdin.end('x');
    assert.deepEqual(await done,{status,signal:null},stdout+stderr);
    assert.equal(stdout.includes("GATE after build owner exited"),status===0);
    assert.equal(readStarted(owned.NTS_MEMORY_LEDGER).find(entry=>entry.id===row.id),undefined,'the preparation job is gone before the route returns');
    if(status===0)assert.match(stdout,/GATE after build owner exited/);
    if(outcome==='missing receipt')assert.match(stderr,/Cargo reported no executable for nts-bench/);
    assert.equal(stdout.includes('DOCTEST prerequisites prepared under'),docs&&status===0,stdout+stderr);
  }finally{child.stdin.end();if(!closed)await done;}
});
