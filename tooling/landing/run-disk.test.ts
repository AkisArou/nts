import { testUserManager, spawnTestUnit } from "../gate/test-unit.ts";
import assert from 'node:assert/strict';
import {test,type TestContext} from 'node:test';
import {randomUUID} from 'node:crypto';
import {chmodSync,mkdirSync,readFileSync,renameSync,writeFileSync} from 'node:fs';
import {execFileSync} from 'node:child_process';
import {join} from 'node:path';
import {fixture} from './run-fixture.ts';
import {fixtureEnvironment} from '../gate/test-environment.ts';
import {ownMemory} from '../gate/test-memory.ts';
import {spawnTest} from '../gate/test-wait.ts';
import {generatedJavaScript} from '../gate/generated-javascript.ts';
import {copyModuleClosure} from '../gate/module-closure-fixture.ts';
import {gitArguments} from '../gate/git-arguments/main.ts';
import type {Ran,RunOptions} from './run.ts';
import {fileInput} from "../gate/reader-inputs/main.ts";
import {TOOLING_DIAGNOSTICS,TOOLING_PROJECT,parseDiagnosticRecord,serializeDiagnosticRecord} from "../gate/tooling-type-records.ts";
import {checkedInventoryOutput} from "../gate/landing-inventory-output.ts";
import {committedInventory} from "./git.ts";
import {landingInventoryPolicy,publishInventories} from "./inventories.ts";
import {Queue} from "./queue.ts";
import {replaceOnce} from "./lock-fixture.ts";
import {API} from "typescript/sync";
import {SourceFacts} from "../gate/source-facts.ts";

/** A waiter in the run's unit: once a disk wait is recorded, the disk returns to `freeBytes`. */
const readmit=(f:ReturnType<typeof fixture>,freeBytes:number)=>`
    import {DiskCapacity} from ${JSON.stringify(new URL('../gate/disk-capacity.ts',import.meta.url).href)};
    import {ownMemory} from ${JSON.stringify(new URL('../gate/test-memory.ts',import.meta.url).href)};
    import {waitFor} from ${JSON.stringify(new URL('../gate/test-wait.ts',import.meta.url).href)};
    const capacity=new DiskCapacity({env:${JSON.stringify(f.memory)},pool:null});
    let ended=false;
    const readmitted=waitFor('a recorded disk wait',()=>capacity.diskWaits().length>0,{stopped:()=>ended?'the run ended without one':undefined})
      .then(()=>ownMemory(${JSON.stringify(join(f.own,'memory'))},{disk:{freeBytes:${freeBytes},freeInodes:100}}));
  `;

function inUnit(t:TestContext,f:ReturnType<typeof fixture>,steps:string[],commit?:string,extra:Partial<RunOptions>={},prelude=''):Ran{
  const unit='nts-test-disk-run-'+randomUUID(),output=join(f.own,'drained.json');
  t.after(()=>{testUserManager('systemctl', ['stop',unit], { env:fixtureEnvironment(t) });});
  const code=generatedJavaScript(`
    import {runLanding} from ${JSON.stringify(new URL('./run.ts',import.meta.url).href)};
    import {registerCommandCloser} from ${JSON.stringify(new URL('../differential/command-entry/main.ts',import.meta.url).href)};
    import {readLedger} from ${JSON.stringify(new URL('../gate/memory-ledger.ts',import.meta.url).href)};
    import {durableRecord} from ${JSON.stringify(new URL('../gate/durable-record.ts',import.meta.url).href)};
    import {declareOwnMembers} from ${JSON.stringify(new URL('../gate/test-cgroup-members.ts',import.meta.url).href)};
    declareOwnMembers(${JSON.stringify(f.memory)},[process.pid]);
    ${prelude}
    let result;
    registerCommandCloser('disk run fixture',{close:context=>durableRecord(${JSON.stringify(output)},{result,context,ledger:readLedger(${JSON.stringify(f.memory.NTS_MEMORY_LEDGER)})})});
    result=await runLanding(${JSON.stringify(f.options(steps,{...(commit?{commit}:{}),...extra}))});
    ${prelude?'ended=true;await readmitted;':''}
  `);
  const env=fixtureEnvironment(t),setenv=Object.entries(env).filter((row):row is [string,string]=>row[1]!==undefined).map(([key,value])=>'--setenv='+key+'='+value);
  const ran=spawnTestUnit(['--unit='+unit,'--collect','--wait','--pipe','--quiet','-p','LimitCORE=0','-p','Nice=19','-p','RuntimeMaxSec=300s','-p','CPUAffinity=0-3 6-31',...setenv,process.execPath,'--input-type=module','-e',code], { env });
  assert.equal(ran.status,0,ran.stdout+ran.stderr);
  const terminal=JSON.parse(readFileSync(output,'utf8'));assert.deepEqual(terminal.ledger,{waiting:[],admitted:[]});assert.deepEqual(terminal.context.failures,[]);
  return terminal.result;
}

test("the real tooling-types gate rejects a forged baseline and publishes the emitter's bytes", t => {
  const f = fixture(t, { coldInstall: false }), gate = join(f.tree, "tooling/gate"), runner = join(gate, "all.sh");
  const stub = join(f.own, "fixture-all.sh"), nodePin = join(f.tree, ".tool-versions");
  renameSync(runner, stub);
  renameSync(nodePin, join(f.own, "fixture-node-pin"));
  const registry = "tooling/gate/tooling-type-projects.ts";
  const registrySource = readFileSync(fileInput(new URL("../gate/tooling-type-projects.ts", import.meta.url)), "utf8");
  const api = new API({ cwd: f.tree }), syntax = api.createSourceFile(join(f.tree, registry), registrySource);
  const declarations = new SourceFacts(registry, registrySource, syntax.sourceFile).moduleDeclarations();
  syntax.dispose();
  api.close();
  // The fixture supplies its own strict Program. Its copied runtime modules
  // still come from the production entry's parsed import and data graph.
  const registryImports = { ...declarations, assets: declarations.assets.filter(asset => asset.kind !== "project-config") };
  copyModuleClosure([{ kind: "file", url: fileInput(new URL("../gate/all.sh", import.meta.url)) },
    { kind: "file", url: fileInput(new URL("../../tsconfig.base.json", import.meta.url)) }, "tooling/gate/tooling-types.ts"],
  f.tree, { declarations: new Map([[registry, registryImports]]) });
  const real = join(gate, "inventory-all.sh");
  renameSync(runner, real);
  renameSync(stub, runner);
  f.control("tooling-types", `exec sh ${JSON.stringify(real)} --call tooling-types`);
  const projects = join(f.tree, registry);
  const privateRegistry = replaceOnce(readFileSync(projects, "utf8"), "directory:'tooling',recursive:true", "directory:'fixture-types',recursive:true");
  writeFileSync(projects, replaceOnce(privateRegistry, "];\n\nexport const typeProjectName", "].slice(0,1) as readonly TypeProject[];\n\nexport const typeProjectName"));
  const module = "fixture-types/subject.ts";
  mkdirSync(join(f.tree, "fixture-types"));
  writeFileSync(join(f.tree, TOOLING_PROJECT), JSON.stringify({ extends: "../tsconfig.base.json", compilerOptions: {
    rootDir: "..", types: [], allowJs: true, checkJs: true, noCheck: false, composite: false, incremental: false,
    declaration: false, declarationMap: false, emitDeclarationOnly: false, noEmit: true,
  }, files: ["../" + module] }));
  const env = { ...f.options([]).env, GIT_AUTHOR_NAME: "fixture", GIT_AUTHOR_EMAIL: "fixture@invalid",
    GIT_COMMITTER_NAME: "fixture", GIT_COMMITTER_EMAIL: "fixture@invalid" };
  const git = (...args: string[]) => execFileSync("git", gitArguments(args), { cwd: f.tree, env, encoding: "utf8" }).trim();
  const put = (file: string, bytes: string) => {
    writeFileSync(join(f.tree, file), bytes);
    git("add", "-f", "--", file);
  };
  mkdirSync(join(f.tree, "results/tooling-types"), { recursive: true });
  const record = (count: number) => serializeDiagnosticRecord({version: 2, projects: { [TOOLING_PROJECT]: {
    modules: [module], counts: count ? { [module]: count } : {}, source: "sha256:" + "a".repeat(64),
  } } });
  put(TOOLING_DIAGNOSTICS, record(0));
  put(module, "export const value = 1;\n");
  git("commit", "-qm", "accepted diagnostics");
  const base = git("rev-parse", "HEAD"), source = { root: f.tree, env };
  const queue = new Queue(join(f.own, "landing"));
  put(TOOLING_DIAGNOSTICS, record(9));
  put(module, 'export const value: number = "wrong";\n');
  git("commit", "-qm", "forged allowance");
  const run = (name: string) => {
    const commit = git("rev-parse", "HEAD"), entry = queue.submit(commit);
    return inUnit(t, f, ["tooling-types"], commit, { run: join(f.run, name), inventoryPolicy: landingInventoryPolicy(source, base, entry) });
  };
  const failed = run("red");
  assert.equal(failed.state, "red", failed.message);
  assert.match(readFileSync(join(failed.run, "tooling-types.log"), "utf8"), /fixture-types\/subject\.ts: strict diagnostics rose from 0 to 1/);
  put(module, "export const value: number = 2;\n");
  git("commit", "-qm", "repair the source");
  const passed = run("green");
  assert.equal(passed.state, "green", passed.message);
  const { body } = checkedInventoryOutput(passed.run, "tooling-types");
  const publication = publishInventories(source, git("rev-parse", "HEAD"), passed);
  assert.equal(committedInventory(source, publication.tip, TOOLING_DIAGNOSTICS), body);
  assert.deepEqual(parseDiagnosticRecord(JSON.parse(body)).projects[TOOLING_PROJECT]?.counts, {});
  assert.equal(readFileSync(join(f.tree, TOOLING_DIAGNOSTICS), "utf8"), record(9));
});

test('a compiler or doctest preparation below the floor waits for statfs, then runs',t=>{
  for(const steps of [['build','tests'],['doctests']]){
  const f=fixture(t);ownMemory(join(f.own,'memory'),{disk:{freeBytes:39*2**30,freeInodes:100}});
  const result=inUnit(t,f,steps,undefined,{},readmit(f,60*2**30));
  assert.equal(result.state,'green',result.message);
  assert.deepEqual(result.steps.map(row=>row.name+' '+row.verdict),steps.includes('build')?['build PASS','tests PASS']:['doctests PASS']);
  const log=readFileSync(join(f.run,(steps.includes('build')?'build':'doctest-preparation')+'.log'),'utf8');
  assert.match(log,/disk: landing build of [0-9a-f]{12} waits for disk: 39\.0 GiB free, below the 40\.0 GiB floor/);
  assert.match(log,/admitted after \d+ s/);
  }
});

/**
 * The landing's build through the real build owner (tooling/gate/build.ts),
 * which reads its own disk again. The command first moves the fixture's disk
 * observation, as other trees' builds did between the landing's admission and
 * its build's command on 2026-11-21 (#951).
 */
function buildOwner(t:TestContext,f:ReturnType<typeof fixture>,freeBytes:number,{target='"$CARGO_TARGET_DIR"',cargo}:{target?:string;cargo?:string}={}):{commit:string;build:string[]}{
  copyModuleClosure(['tooling/gate/build.ts'],f.tree);
  for(const args of [['add','.'],['commit','-qm','private build owner']]){
    const wrote=spawnTest('git',gitArguments(args),{cwd:f.tree,env:fixtureEnvironment(t),encoding:'utf8'});assert.equal(wrote.status,0,wrote.stderr);
  }
  const head=spawnTest('git',gitArguments(['rev-parse','HEAD']),{cwd:f.tree,env:fixtureEnvironment(t),encoding:'utf8'});assert.equal(head.status,0,head.stderr);
  const script=join(f.own,'build-owner.sh'),memory=JSON.stringify(join(f.own,'memory'));
  // With a fixture `cargo` first on PATH the owner compiles through it; without one it only admits (--no-compiler).
  const bin=join(f.own,'cargo-bin');
  if(cargo!==undefined){mkdirSync(bin,{recursive:true});writeFileSync(join(bin,'cargo'),'#!/bin/sh\n'+cargo);chmodSync(join(bin,'cargo'),0o755);}
  writeFileSync(script,`#!/bin/sh
${JSON.stringify(process.execPath)} --input-type=module -e 'import {ownMemory} from ${JSON.stringify(new URL('../gate/test-memory.ts',import.meta.url).href)};ownMemory(${memory},{disk:{freeBytes:${freeBytes},freeInodes:100}});' || exit 1
${cargo===undefined?'':`PATH=${JSON.stringify(bin)}:"$PATH" `}CARGO_TARGET_DIR=${target} exec ${JSON.stringify(process.execPath)} ${JSON.stringify(join(f.tree,'tooling/gate/build.ts'))} --profile nts-dev${cargo===undefined?' --no-compiler':''}
`);
  chmodSync(script,0o755);
  return {commit:head.stdout.trim(),build:[script]};
}

test('the build owner waits for statfs when the disk moves below the floor after the landing admitted it',t=>{
  const f=fixture(t);ownMemory(join(f.own,'memory'),{disk:{freeBytes:60*2**30,freeInodes:100}});
  const {commit,build}=buildOwner(t,f,39*2**30);
  const result=inUnit(t,f,['build'],commit,{build},readmit(f,60*2**30));
  const log=readFileSync(join(f.run,'build.log'),'utf8');
  assert.equal(result.state,'green',result.message+'\n'+log);
  assert.deepEqual(result.steps.map(row=>row.name+' '+row.verdict),['build PASS']);
  assert.match(log,/the nts-dev build waits for disk: 39\.0 GiB free/);
});

test('a disk-full step runs again once after readmission; a second disk-full holds the landing by name',t=>{
  for(const control of ['disk-full','always-disk-full']){
    const f=fixture(t);f.control('tests',control);
    const result=inUnit(t,f,['tests']);
    const [tests]=result.steps;
    if(control==='disk-full'){
      assert.equal(result.state,'green',result.message);assert.equal(tests?.verdict,'PASS');assert.equal(tests?.attempt,2);
    }else{
      assert.equal(result.state,'held',result.message);assert.equal(tests?.verdict,'INSTRUMENT');assert.equal(tests?.instrument?.kind,'disk-full');
      assert.equal(tests?.attempt,2,'retried once, never again');
      assert.match(result.message,/tests INSTRUMENT: disk full twice: disk full \(ENOSPC\)/);
    }
  }
});

test('a step whose own output says ENOSPC runs again once; printing it and failing for another reason is red after that one retry',t=>{
  // output-disk-full: the text, then a pass once the disk admits again.
  // prints-disk-full: the text every time, and a failure of its own.
  for(const control of ['output-disk-full','prints-disk-full']){
    const f=fixture(t);f.control('tests',control);
    const result=inUnit(t,f,['tests']);
    const [tests]=result.steps;
    assert.equal(f.calls().filter(call=>call.startsWith('tests ')).length,2,`${control}: exactly one retry`);
    assert.equal(tests?.attempt,2,`${control}: its second attempt is its verdict`);
    if(control==='output-disk-full'){
      assert.equal(result.state,'green',result.message);assert.equal(tests?.verdict,'PASS');
    }else{
      assert.equal(result.state,'red',result.message);assert.equal(tests?.verdict,'FAIL');
      assert.equal(tests?.reason,'exit 1; disk full again after one retry');
      assert.match(result.message,/^tests FAIL; log /);
    }
  }
});

test('a compile error in the real build owner publishes no instrument and refuses the change',t=>{
  // The landing's build now carries the step-result protocol: a compile error must stay the change's own failure.
  const f=fixture(t);ownMemory(join(f.own,'memory'),{disk:{freeBytes:60*2**30,freeInodes:100}});
  const {commit,build}=buildOwner(t,f,60*2**30,{cargo:'echo "error[E0308]: mismatched types" >&2\nexit 101\n'});
  const result=inUnit(t,f,['build','tests'],commit,{build});
  const log=readFileSync(join(f.run,'build.log'),'utf8');
  assert.equal(result.state,'red',result.message+'\n'+log);assert.match(log,/error\[E0308\]/);
  assert.match(result.message,/^build FAIL; log /);
  assert.deepEqual(result.steps.map(row=>row.name+' '+row.verdict),['build FAIL','tests NOT RUN']);
  assert.equal(result.steps[0]?.reason,'exit 101');assert.equal(result.steps[0]?.instrument,undefined);
  assert.equal(result.steps[1]?.needs,'build');
});
