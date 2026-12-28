import {gitArguments} from "./git-arguments/main.ts";
import {assignTestValues,testEnvironment,fixtureEnvironment} from "./test-environment.ts";
// What owed.mjs maps a changed path to, on this tree:
//
//   node --test tooling/gate/owed.test.mjs
//
// Each case is a path whose reach is known, and the steps it must owe (and,
// where it matters, must not): a mapping that loses one owes too little
// silently, which is the failure owed.mjs exists to prevent.
import { test } from "node:test";
import {queryObjects} from "node:v8";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { chmodSync, existsSync, globSync, mkdirSync, mkdtempSync, readFileSync, renameSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { join, relative } from "node:path";
import { tmpdir } from "node:os";
import { fileURLToPath } from "node:url";
import { allSteps, changedPaths, covering, gateSteps, RULES, interopBuiltWith, interopOwed, owed, parseNameStatus, selectorObservations, selfTest, stepInputs, targetFiles, TREE_CHECKS, WIDE } from "./owed.mjs";
import * as policy from "./owed.mjs";
import {preciseChange} from "./precise-changes.ts";
import {STEPS} from "./step-table.mjs";
import {programOracleConsumers} from "./program-oracle-consumers.ts";
import {auditTestHost} from "./test-host-audit.ts";
import {spawnTest} from './test-wait.ts';
import {testScratch} from './test-scratch.ts';
import {RUST_RUNTIME_DECLARATIONS,rustSelectorTrust} from './rust-selector-selection.ts';
import {FULL_GATE_RECORD,parseFullGateRecord} from './full-gate-census.ts';
import {checkedInventoryOutput} from './landing-inventory-output.ts';
import {readDependencyCatalog} from '../inputs/dependency-catalog.ts';
import {discoverToolingTests,validateToolingCompilerReads} from './tooling-discovery.ts';
import {assertAcceptedDocumentationClosures,documentationReaders,selectorFixture,stockSelectorFacts} from './selector-observations-fixture.ts';
import {fullSelectorRepository,smallSelectorRepository} from './selector-repository-fixture.ts';
import {withCommittedSelectorSource} from './owed-range.ts';
import {linkTree} from '../inputs/linker.ts';
import {cargoBuildInputs,cargoCompileInventory,rustIncludes} from './rust-compile-inputs.ts';
import {fileInput} from './reader-inputs/main.ts';

test('the real selector self-test preserves ordinary order with an explicit missing catalog',t=>{
  class InferenceSnapshot {}
  /** @type {WeakRef<Map<unknown,unknown>>|undefined} */
  let inference;
  let snapshots=0,refuse=false;
  const set=Map.prototype.set;
  // Observe the actual inference cache, rather than a second fixture cache.
  // Its metadata is a complete snapshot; the final memo stores detached facts.
  // MockTracker retains call arguments, including the snapshots being measured.
  // This plain wrapper owns no call history and is restored even on failure.
  t.after(()=>{Map.prototype.set=set;});
  Map.prototype.set=function(key,value){
    const result=set.call(this,key,value),snapshot=value?.metadata;
    if(snapshot&&Array.isArray(snapshot.observations)&&Array.isArray(snapshot.moduleFiles)){
      inference=new WeakRef(this);
      if(snapshots===0||refuse)Object.setPrototypeOf(snapshot,InferenceSnapshot.prototype);
      snapshots++;
      if(refuse)throw Error('inference lifetime injected discovery failure');
    }
    return result;
  };
  const trust={acceptedRustRecordBlob:null,dependencyCatalog:null};
  assert.equal(selfTest(trust),null);
  assert.ok(snapshots>0);
  assert.equal(inference?.deref()?.size??0,0,'step inference is empty once the graph is built');
  assert.equal(queryObjects(InferenceSnapshot),0,'completed inference snapshots are released');
  const inputs=stepInputs(trust),captured=snapshots;
  assert.equal(selfTest(trust),null);
  assert.equal(stepInputs(trust),inputs,'a later call reuses the same memoized final graph');
  assert.equal(snapshots,captured,'clearing transaction state causes no later recomputation');
  refuse=true;
  assert.throws(()=>stepInputs({acceptedRustRecordBlob:'0'.repeat(40),dependencyCatalog:null}),/inference lifetime injected discovery failure/);
  assert.equal(inference?.deref()?.size??0,0,'an exceptional discovery also clears its inference cache');
  assert.equal(queryObjects(InferenceSnapshot),0,'exceptional discovery releases completed snapshots');
});

test('the current-catalog selector self-test rejects lost LLVM benches reach',()=>{
  const root=fileURLToPath(new URL('../..',import.meta.url)),trust=rustSelectorTrust(root);
  const catalog=readDependencyCatalog(trust.dependencyCatalog??null,root);
  assert.equal(catalog.state,'current',catalog.state==='pending'?catalog.reason:'');
  const backend=RULES.find(row=>row.name==='the LLVM backend');assert.ok(backend);
  const steps=backend.steps;
  try{
    backend.steps=steps.filter(step=>step!=='benches');
    const failure=selfTest(trust);assert.ok(failure);
    assert.match(failure,/LLVM backend does not owe benches.*current catalog/);
  }finally{backend.steps=steps;}
});

test('the full selector population has its actual wide integrity owner',()=>{
  const rows=owed([{path:'tooling/gate/selector-population.test.ts',added:false}]);
  const owner=rows.find(row=>row.name==='a tooling test entry');assert.ok(owner);
  assert.deepEqual(owner.steps,['integrity']);assert.ok('wide' in owner);assert.equal(owner.wide,true);
});

test('Rust selector data retains fingerprint safety and owes its actual records and census readers',()=>{
  for(const path of ['tooling/gate/rust-runtime-inputs.json','results/gate-inputs/rust-runtime.json']){
    assert.ok(policy.SELECTOR_POLICY_DATA.includes(path));
    const rules=owed([{path,sameMode:true,before:"{}",after:'{"changed":true}'}]);
    assert.ok(!rules.some(rule=>rule.full),path);
    const steps=gateSteps(rules);
    assert.ok(steps.includes('records'),path+' is checked by derivation');
    assert.ok(steps.includes('gate-inputs'),path+' is consumed by the census');
  }
});

test('Rust sources, Cargo manifests and lockfiles, and runtime declarations owe the structure tree check',()=>{
  const step='rust-runtime-structure';
  assert.equal(policy.LANDING[step].form,'tree');
  assert.equal(STEPS.find(row=>row.name===step)?.treeOnly,true);
  const observations=selectorFixture();
  for(const path of ['compiler/codegen/llvm/src/frames.rs','compiler/core/tests/read_proven_slots.rs',
    'Cargo.toml','compiler/core/Cargo.toml','Cargo.lock','tooling/example/Cargo.lock',RUST_RUNTIME_DECLARATIONS]){
    const rules=owed([{path,added:path.endsWith('.rs')}],undefined,observations);
    const rule=rules.find(row=>row.name==='a Rust runtime structure input');
    assert.deepEqual(rule?.paths,[path],path);
    assert.deepEqual(rule?.steps,[step],path);
    assert.ok(gateSteps(rules).includes(step),path);
  }
});

test('unknown or incomplete CLI requests fail before the first Git call',t=>{
  const root=mkdtempSync(join(tmpdir(),'owed-arguments-'));t.after(()=>rmSync(root,{recursive:true,force:true}));
  const bin=join(root,'bin'),marker=join(root,'git-called');mkdirSync(bin);
  const trap=join(bin,'git-trap.cjs');
  writeFileSync(trap,`#!${process.execPath}\nrequire('node:fs').writeFileSync(${JSON.stringify(marker)},'called');process.exit(97);\n`,{mode:0o755});
  symlinkSync(trap,join(bin,'git'));
  const env=fixtureEnvironment(t,{PATH:bin+':'+fixtureEnvironment(t).PATH});
  /** @type {[string[],string][]} */
  const invalid=[
    [['--no-such-flag'],'--no-such-flag'],[['unexpected'],'unexpected'],
    [['--since'],'--since'],[['--commit'],'--commit'],[['--range'],'--range'],
    [['--since','--no-such-flag'],'--since'],[['--full-census','--no-such-flag'],'--no-such-flag'],
    [['--record'],'--record'],[['--full-census','--initialize'],'--initialize'],
    [['--commit','HEAD','--run'],'--run'],[['--since','HEAD','--commit','HEAD'],'--since'],
    [['--run','--run'],'--run'],[['--self-test','--run'],'--self-test'],
    [['--full-census','--since','HEAD'],'--since'],[['--since',''],'--since'],
  ];
  for(const [args,named] of invalid){
    const result=spawnTest(process.execPath,[fileURLToPath(new URL('./owed.mjs',import.meta.url)),...args],{cwd:root,env,encoding:'utf8'});
    assert.equal(result.status,2,result.stdout+result.stderr);
    assert.ok(result.stderr.includes(named),result.stderr);assert.match(result.stderr,/usage:.*owed.mjs/);
    assert.match(result.stderr,/--self-test/);assert.match(result.stderr,/--full-census/);
    assert.equal(result.stdout,'');assert.equal(existsSync(marker),false,'invalid requests perform no Git work');
  }
});

test('every documented argument form is accepted without rewriting its tokens',()=>{
  const forms=[[],['--run'],['--since','HEAD'],['--since','HEAD','--run'],['--commit','HEAD'],
    ['--range','HEAD^..HEAD'],['--range','HEAD^..HEAD','--run'],['--self-test'],
    ['--full-census'],['--full-census','--json'],['--full-census','--record'],
    ['--full-census','--record','--initialize'],['--full-census','--record','--initialize','--json']];
  for(const args of forms){const before=[...args];assert.doesNotThrow(()=>policy.validateArguments(args));assert.deepEqual(args,before);}
});

test('the census CLI initializes and retires a tracked fallback path in an owned repository',t=>{
  const root=testScratch(t,'owed-census');
  const put=(/** @type {string} */ name,/** @type {string} */ value)=>{mkdirSync(join(root,name,'..'),{recursive:true});writeFileSync(join(root,name),value);};
  put('Cargo.toml','[package]\nname="owed-arguments"\nversion="0.0.0"\nedition="2021"\n');put('src/lib.rs','');
  put('Cargo.lock','# This file is automatically @generated by Cargo.\n# It is not intended for manual editing.\nversion = 4\n\n[[package]]\nname = "owed-arguments"\nversion = "0.0.0"\n');
  put(RUST_RUNTIME_DECLARATIONS,JSON.stringify({version:1,targets:[{
    target:{source:'src/lib.rs',name:'owed_arguments',kind:['lib']},declarations:{imports:[],assets:[]},
  }]}));
  put('tooling/gate/all.sh','#!/bin/sh\nif [ "$1" = --list ]; then printf "%s\\n" build tests tooling; exit; fi\nstep "tests" true\nstep "tooling" node tooling/entry.test.ts\n');
  put('tooling/gate/tooling-test-exclusions.json','[]');put('tooling/entry.test.ts','');
  put('tooling/gate/run.mjs','');
  const retired='unplaced-census-control.txt';
  put(retired,'unplaced input\n');
  const env=fixtureEnvironment(t);
  const git=(/** @type {...string} */ ...args)=>{
    const result=spawnTest('git',gitArguments(args),{cwd:root,env,encoding:'utf8'});assert.equal(result.status,0,result.stderr);
    return result.stdout;
  };
  const census=(/** @type {...string} */ ...args)=>{
    const result=spawnTest(process.execPath,[fileURLToPath(new URL('./owed.mjs',import.meta.url)),'--full-census',...args],{cwd:root,env,encoding:'utf8'});
    assert.equal(result.status,0,result.stdout+result.stderr);
    return result.stdout;
  };
  const record=()=>parseFullGateRecord(JSON.parse(readFileSync(join(root,FULL_GATE_RECORD),'utf8')));
  git('init','--quiet','--initial-branch=main');
  git('add','.');git('commit','-qm','initial census inputs');
  const initial=JSON.parse(census('--record','--initialize','--json'));
  assert.ok(initial.census.tracked>0);
  assert.deepEqual(initial.problems,[]);
  const before=record();
  assert.ok(before.files.includes(retired));
  git('add',FULL_GATE_RECORD);git('commit','-qm','track the census record');
  assert.match(census(),/gate input placement:.*tracked files/);

  git('rm',retired);git('commit','-qm','retire one fallback path');
  const run=testScratch(t,'owed-census-output'),owned=fixtureEnvironment(t);
  assignTestValues(owned,{NTS_GATE_STEP:'gate-inputs',NTS_GATE_RUN_DIR:run});
  const measured=spawnTest(process.execPath,[fileURLToPath(new URL('./owed.mjs',import.meta.url)),'--full-census'],{cwd:root,env:owned,encoding:'utf8'});
  assert.equal(measured.status,0,measured.stdout+measured.stderr);
  assert.match(measured.stdout,/improved, record pending: full-gate inventory/);
  assert.deepEqual(record(),before,'the step never rewrites the checkout');
  const recorded=JSON.parse(census('--record','--json'));
  assert.deepEqual(recorded.problems,[]);
  const after=record();
  assert.equal(checkedInventoryOutput(run,'gate-inputs').body,readFileSync(join(root,FULL_GATE_RECORD),'utf8'));
  assert.equal(after.version,2);
  assert.deepEqual(after.files,before.files.filter(path=>path!==retired));
  assert.deepEqual(after.policy,recorded.census.policy);
  git('add',FULL_GATE_RECORD);git('commit','-qm','track the refreshed census');
  assert.equal(git('status','--porcelain'),'');
  assert.deepEqual(JSON.parse(census('--json')),recorded);
  assert.match(census('--record'),/gate input placement:.*tracked files/);
  assert.equal(git('status','--porcelain'),'');
});

test("input ancestry queries retain declaration order after replacement and reinsertion", () => {
  const inputs = stepInputs(), paths = ["__input_query__/a/b", "__input_query__", "__input_query__/a", "__input_query_other__"];
  try {
    for (const [index, path] of paths.entries()) inputs.set(path, new Set([String(index), "shared"]));
    const compare = () => {
      const control = new Map(inputs);
      for (const path of [...paths, "__input_query__/a/b/child", "__input_query_other__/a"]) {
        assert.deepEqual([...covering(inputs, path)], [...covering(control, path)], path);
      }
    };
    compare();
    inputs.set(paths[0], new Set(["replaced"])); compare();
    inputs.delete(paths[1]); inputs.set(paths[1], new Set(["reinserted"])); compare();
  } finally { for (const path of paths) inputs.delete(path); }
});

const stepsFor = (...paths) => gateSteps(owed(paths.map((path) => ({ path, added: false }))));
const changeOwes = (changes) => gateSteps(owed(changes));

/**
 * @template T
 * @param {import("node:test").TestContext} t
 * @param {(options:ReturnType<typeof rustSelectorTrust>&{projectBase:import("./owed-range.ts").CommittedSelectorSource})=>T} operation
 */
function withPrivateProjectBase(t, operation) {
  const repo = join(testScratch(t, "owed-project-base"), "repo");
  const {env} = fullSelectorRepository(t, repo, fixtureEnvironment(t));
  const trust = rustSelectorTrust(fileURLToPath(new URL("../..",import.meta.url)));
  return withCommittedSelectorSource(repo, projectBase=>operation({...trust,projectBase}), env);
}

test('stock selector fixture facts match the live reader graph',()=>{
  const observations=selectorObservations(),{reach,byteReaders,toolingReach,tracked}=observations.graph;
  const root=fileURLToPath(new URL('../..',import.meta.url));
  const readers={...stockSelectorFacts.jvm,...stockSelectorFacts.workspace};
  for(const [path,expected] of Object.entries(readers)){
    const actual=covering(reach,path);
    for(const step of expected)assert.ok(actual.has(step),`${path} must be read by ${step}; found ${[...actual].join(', ')}`);
  }
  for(const added of [false,true]){
    const lookup=owed([{path:'tooling/jvm/member-name.ts',added}],undefined,observations);
    const initializer=owed([{path:'tooling/android/module-initializer.sh',added}],undefined,observations);
    assert.ok(!lookup.some(row=>row.full),'the member lookup has declared readers');
    assert.ok(!initializer.some(row=>row.full),'the initializer has declared readers');
    assert.equal(interopOwed(lookup),'all');
    assert.equal(interopOwed(initializer),null);
  }
  const notebooks=[...new Set([...reach.keys(),...byteReaders.keys()])]
    .filter(path=>/^docs\/records\/notebooks\/[^/]+\.md$/.test(path));
  assert.deepEqual(documentationReaders(root,[...tracked].filter(path=>reach.has(path))),stockSelectorFacts.documentationReaders);
  assertAcceptedDocumentationClosures(root);
  for(const path of new Set([...stockSelectorFacts.acceptedDocumentation,...notebooks])){
    const expected=stockSelectorFacts.documentationReach[path==='docs/plan.md'?'plan':'notebook'];
    assert.deepEqual([...covering(reach,path)].sort(),expected.steps,`${path} step readers`);
    assert.deepEqual([...covering(byteReaders,path)].sort(),expected.bytes,`${path} byte readers`);
    assert.deepEqual([...toolingReach.covering(path)].sort(),expected.tests,`${path} tooling readers`);
    assert.deepEqual(gateSteps(owed([{path,before:'# Before\n',after:'# After\n',sameMode:true}],undefined,observations)),TREE_CHECKS,path);
  }
});

test('the JVM member audit owns its actual source roots and stays outside documentation',t=>{
  for(const path of ['compiler/core/src/lib.rs','runtime/jvm/NtsRuntime.java','tooling/full-check/keep.json'])
    assert.ok([...covering(stepInputs(),path)].includes('jvm-members'),path);
  assert.ok(![...covering(stepInputs(),'docs/architecture.md')].includes('jvm-members'));
  assert.ok(!stepsFor('docs/architecture.md').includes('jvm-members'));
  const directories=policy.inputDirectoryDeclarations().filter(row=>row.reader==='tooling/jvm/members.ts');
  assert.deepEqual(directories.map(row=>[row.directory,row.kind]),[['compiler','inspection'],['runtime/jvm','inspection'],['tooling','inspection']]);
  const added = {path:'tooling/jvm/new-input.data',added:true};
  const removed = {path:'runtime/jvm/removed-input.java',deleted:true};
  assert.ok(changeOwes([added]).includes('jvm-members'),added.path);
  withPrivateProjectBase(t,options=>{
    assert.ok(gateSteps(owed([removed],options)).includes('jvm-members'),removed.path);
  });
  for(const path of ['tooling/jvm/members.ts','tooling/jvm/member-catalogue.ts','tooling/jvm/member-grammar.ts'])
    assert.ok(stepsFor(path).includes('jvm-members'),path);
});

test('declared byte consumers survive the actual comments-only precision decision',()=>{
  const model=JSON.parse(readFileSync(new URL('../../compiler/codegen/jvm/member-names.json',import.meta.url),'utf8'));
  const change={path:'tooling/jvm/member-name.ts',before:'// plain prose\nexport const value=1;\n',
    after:'// '+model.prefix+'\nexport const value=1;\n',sameMode:true};
  assert.equal(preciseChange(change),'comments');
  assert.ok(gateSteps(owed([change])).includes('jvm-members'));
  assert.ok(!gateSteps(owed([{...change,path:'docs/architecture.md'}])).includes('jvm-members'));
});

test('the whole tooling suite fallback preserves comment-only selection', () => {
  const path = 'tooling/fixture/input.ts';
  const entry = 'tooling/fixture/reader.test.ts';
  const change = { path, before: '// Before\nexport const value = 1;\n', after: '// After\nexport const value = 1;\n', sameMode: true };
  const observations = selectorFixture();
  observations.graph.byteReaders.set(path, new Set(['tooling', 'integrity']));
  const testReach = new Map([[path, new Set([entry])]]);
  const named = owed([change], undefined, {
    ...observations,
    graph: { ...observations.graph, toolingReach: { covering: input => covering(testReach, input) } },
  });
  const whole = owed([change], undefined, observations);
  const expected = [...TREE_CHECKS, 'tooling', 'integrity'];

  assert.deepEqual(policy.toolingOwed(named), [entry]);
  assert.deepEqual(gateSteps(named), expected);
  assert.equal(policy.toolingOwed(whole), 'all');
  assert.ok(whole.some(row => row.name.startsWith('the whole tooling suite') && row.paths.includes(path)));
  assert.deepEqual(gateSteps(whole), expected);
});

test('declared byte readers retain exact, future and deleted inputs without borrowing private populations',t=>{
  const root=mkdtempSync(join(tmpdir(),'owed-byte-readers-'));t.after(()=>rmSync(root,{recursive:true,force:true}));
  const put=(/** @type {string} */ path,/** @type {string} */ text)=>{mkdirSync(join(root,path,'..'),{recursive:true});writeFileSync(join(root,path),text);};
  put('Cargo.toml','[package]\nname="byte-fixture"\nversion="0.0.0"\nedition="2021"\n');put('src/lib.rs','');
  put('tooling/gate/all.sh',`#!/bin/sh
if [ "$1" = --list ]; then printf '%s\\n' proof private; exit; fi
step "proof" node tooling/private/reader.ts
step "private" node tooling/private/fixture.ts
`);
  put('tooling/gate/run.mjs','');put('tooling/gate/tooling-test-exclusions.json','[]');put('tooling/empty.test.ts','');
  put('tooling/gate/reader-inputs/main.ts','export const dataDirectory=url=>url;export const inspectionDirectory=url=>url;export const fileInput=url=>url;export const fixtureInput=(url,options)=>({url,...options});');
  put('tooling/private/reader.ts',`import {dataDirectory,inspectionDirectory,fileInput} from '../gate/reader-inputs/main.ts';
import './code.ts';import '../utility-samples/owned.cjs';
const data=dataDirectory(new URL('./data/',import.meta.url));const bytes=fileInput(new URL('./bytes.ts',import.meta.url));const inspected=inspectionDirectory(new URL('../census/',import.meta.url));const utilities=inspectionDirectory(new URL('../utility-samples/',import.meta.url));const platform=dataDirectory(new URL('../apple/',import.meta.url));
`);
  put('tooling/private/fixture.ts',`import {fixtureInput} from '../gate/reader-inputs/main.ts';
const child=fixtureInput(new URL('./reader.ts',import.meta.url),{dataNamespaces:{'tooling/private/data':'private-fixture'}});
`);
  for(const path of ['tooling/private/code.ts','tooling/private/bytes.ts','tooling/private/data/case.ts','tooling/census/unexecuted.ts'])put(path,'export const value=1;\n');
  put('tooling/apple/owned.sh','#!/bin/sh\nexit 0\n');
  const programs=['host.cjs','host.mjs','host.js','host.mts','host.cts','host.ts','host.tsx','host.jsx','host.sh','host.py','Host.java'];
  for(const name of [...programs,'owned.cjs'])put('tooling/utility-samples/'+name,'// implementation body\n');
  for(const name of ['types.d.ts','types.d.mts','types.d.cts'])put('tooling/utility-samples/'+name,'export type Value=string;\n');
  put('tooling/utility-samples/command','#!/bin/sh\nexit 0\n');
  put('tooling/utility-samples/executable','opaque executable body\n');chmodSync(join(root,'tooling/utility-samples/executable'),0o755);
  put('tooling/utility-samples/named-list','# data, not a shell program\nname: reason\n');put('tooling/utility-samples/metadata.json','{}\n');
  const env=fixtureEnvironment(t);
  for(const args of [['init','--quiet'],['add','.']]){
    const result=spawnTest('git',gitArguments(args),{cwd:root,env,encoding:'utf8'});assert.equal(result.status,0,result.stderr);
  }
  const script=`import {owed,gateSteps,stepInputs,covering} from ${JSON.stringify(new URL('./owed.mjs',import.meta.url).href)};
import {preciseChange} from ${JSON.stringify(new URL('./precise-changes.ts',import.meta.url).href)};
const paths=['tooling/private/data/case.ts','tooling/private/bytes.ts','tooling/private/code.ts'];
const rows=paths.map(path=>{const change={path,before:'// plain prose\\nexport const value=1;\\n',after:'// altered prose\\nexport const value=1;\\n',sameMode:true};return {path,precise:preciseChange(change),steps:gateSteps(owed([change]))};});
const future=['tooling/private/data/new.bin','tooling/private/data/deleted.bin'].map(path=>({path,steps:[...covering(stepInputs(),path)]}));
const inspected=owed([{path:'tooling/census/unexecuted.ts',added:false}]);
const inspectionChanges=['tooling/utility-samples/future.ts','tooling/utility-samples/deleted.json'].map((path,index)=>{const change={path,...(index?{deleted:true}:{added:true})};const selected=owed([change]);return {path,steps:gateSteps(selected),full:selected.some(row=>row.fallback)};});
const utilities=${JSON.stringify([...['host.cjs','host.mjs','host.js','host.mts','host.cts','host.ts','host.tsx','host.jsx','host.sh','host.py','Host.java'],'command','executable','owned.cjs','types.d.ts','types.d.mts','types.d.cts','named-list','metadata.json'])}.map(name=>{const path='tooling/utility-samples/'+name;return {name,full:owed([{path,added:false}]).some(row=>row.fallback),reach:[...covering(stepInputs(),path)]};});
const explicit=owed([{path:'tooling/apple/owned.sh',added:false}]);
console.log(JSON.stringify({rows,future,utilities,inspectionChanges,explicit:{steps:gateSteps(explicit),full:explicit.some(row=>row.fallback),reach:[...covering(stepInputs(),'tooling/apple/owned.sh')]},inspected:{reach:[...covering(stepInputs(),'tooling/census/unexecuted.ts')],full:inspected.some(row=>row.fallback)}}));`;
  const result=spawnTest(process.execPath,['--input-type=module','-e',script],{cwd:root,env,encoding:'utf8'});
  assert.equal(result.status,0,result.stdout+result.stderr);const {rows,future,utilities,inspectionChanges,explicit,inspected}=JSON.parse(result.stdout);
  for(const row of rows)assert.equal(row.precise,'comments',row.path);
  assert.ok(rows[0].steps.includes('proof'));assert.ok(!rows[0].steps.includes('private'));
  for(const step of ['proof','private']){assert.ok(rows[1].steps.includes(step));assert.ok(!rows[2].steps.includes(step));}
  for(const row of future){assert.ok(row.steps.includes('proof'),row.path);assert.ok(!row.steps.includes('private'),row.path);}
  assert.ok(inspected.reach.includes('proof'));assert.ok(inspected.full,'a tracked instrument inspected only as bytes keeps its execution fallback');
  for(const row of utilities){assert.ok(row.reach.includes('proof'));assert.equal(row.full,row.name!=='owned.cjs',row.name+' inspection alone never places code or metadata');}
  for(const row of inspectionChanges){assert.ok(row.steps.includes('proof'),row.path);assert.ok(row.full,row.path+' keeps fallback despite its byte reader');}
  assert.ok(explicit.reach.includes('proof'));assert.ok(explicit.steps.includes('interop'));assert.ok(!explicit.full,'an existing explicit validation rule retains its ownership');
});

test('structural readers survive prose and records shortcuts without becoming byte or placement claims',t=>{
  const root=mkdtempSync(join(tmpdir(),'owed-metadata-'));t.after(()=>rmSync(root,{recursive:true,force:true}));
  const put=(/** @type {string} */ path,/** @type {string} */ text)=>{mkdirSync(join(root,path,'..'),{recursive:true});writeFileSync(join(root,path),text);};
  put('Cargo.toml','[package]\nname="metadata-fixture"\nversion="0.0.0"\nedition="2021"\n');put('src/lib.rs','');
  put('tooling/gate/all.sh',`#!/bin/sh
if [ "$1" = --list ]; then printf '%s\\n' names private; exit; fi
step "names" node tooling/private/reader.ts
step "private" node tooling/private/fixture.ts
`);
  put('tooling/gate/run.mjs','');put('tooling/gate/tooling-test-exclusions.json','[]');put('tooling/empty.test.ts','');
  put('tooling/gate/reader-inputs/main.ts','export const directoryMembership=url=>url;export const optionalFile=url=>url;export const dataDirectory=url=>url;export const fixtureInput=(url,options)=>({url,...options});');
  put('tooling/private/reader.ts',`import {directoryMembership,optionalFile,dataDirectory} from '../gate/reader-inputs/main.ts';
directoryMembership(new URL('../..',import.meta.url));
directoryMembership(new URL('../../docs/catalogue/',import.meta.url));
directoryMembership(new URL('../../results/benchmarks/runs/',import.meta.url));
optionalFile(new URL('../../docs/optional.md',import.meta.url));
dataDirectory(new URL('../../docs/private/',import.meta.url));directoryMembership(new URL('../../docs/private/',import.meta.url));`);
  put('tooling/private/fixture.ts',`import {fixtureInput} from '../gate/reader-inputs/main.ts';fixtureInput(new URL('./reader.ts',import.meta.url),{dataNamespaces:{'docs/private':'private data'}});`);
  put('docs/catalogue/existing.md','old prose');put('docs/private/only.md','production');put('results/benchmarks/runs/existing.json','{}');
  const env=fixtureEnvironment(t);
  for(const args of [['init','--quiet'],['add','.']]){const result=spawnTest('git',gitArguments(args),{cwd:root,env,encoding:'utf8'});assert.equal(result.status,0,result.stderr);}
  const script=`import {owed,gateSteps,inputMetadataDeclarations} from ${JSON.stringify(new URL('./owed.mjs',import.meta.url).href)};
const choose=changes=>{const rules=owed(changes);return {steps:gateSteps(rules),structural:rules.filter(row=>row.name.startsWith('directory membership')).map(row=>row.name)};};
const prose={path:'docs/catalogue/existing.md',sameMode:true,before:'old prose',after:'new prose'};
const detached=inputMetadataDeclarations();for(const row of detached.memberships){row.entries.length=0;row.steps.length=0;row.context.entry='mutated';row.context.dataNamespaces['docs/catalogue']='invented';}
console.log(JSON.stringify({edit:choose([prose]),add:choose([{path:'docs/catalogue/new.md',added:true}]),
deleted:choose([{path:'docs/catalogue/existing.md',deleted:true}]),
rename:choose([{path:'docs/catalogue/existing.md',deleted:true},{path:'docs/catalogue/new.md',added:true}]),
optional:choose([{path:'docs/optional.md',added:true}]),root:choose([{path:'README.md',added:true}]),
privateData:choose([{path:'docs/private/only.md',deleted:true}]),
recordEdit:choose([{path:'results/benchmarks/runs/existing.json',sameMode:true}]),
recordAdd:choose([{path:'results/benchmarks/runs/new.json',added:true}]),metadata:inputMetadataDeclarations()}));`;
  const result=spawnTest(process.execPath,['--input-type=module','-e',script],{cwd:root,env,encoding:'utf8'});
  assert.equal(result.status,0,result.stdout+result.stderr);const value=JSON.parse(result.stdout);
  for(const key of ['edit','recordEdit'])for(const step of ['names','private'])assert.ok(!value[key].steps.includes(step),key+' content does not change names');
  for(const key of ['add','deleted','rename','optional','root','recordAdd'])for(const step of ['names','private'])assert.ok(value[key].steps.includes(step),key+' retains '+step);
  assert.ok(value.privateData.steps.includes('names'));assert.ok(!value.privateData.steps.includes('private'));
  assert.ok(value.metadata.memberships.some((/** @type {import('./reader-inputs/main.ts').MembershipDeclaration} */ row)=>row.directory===''&&row.reader==='tooling/private/reader.ts'));
  assert.ok(value.metadata.memberships.some((/** @type {import('./reader-inputs/main.ts').MembershipDeclaration} */ row)=>row.context.entry==='tooling/private/reader.ts'&&row.context.dataNamespaces['docs/private']==='private data'));
  assert.ok(value.metadata.optionalFiles.every((/** @type {import('./reader-inputs/main.ts').OptionalFileDeclaration} */ row)=>row.path==='docs/optional.md'&&row.present===false));
});

test('the runner handover retains structural obligations and optional-file provenance',t=>{
  const root=mkdtempSync(join(tmpdir(),'owed-metadata-handover-'));t.after(()=>rmSync(root,{recursive:true,force:true}));
  const put=(/** @type {string} */ path,/** @type {string} */ text)=>{mkdirSync(join(root,path,'..'),{recursive:true});writeFileSync(join(root,path),text);};
  put('Cargo.toml','[package]\nname="handover-fixture"\nversion="0.0.0"\nedition="2021"\n');put('src/lib.rs','');
  put('tooling/gate/all.sh',`#!/bin/sh
if [ "$1" = --list ]; then printf '%s\\n' profile addons tooling; exit; fi
step "profile" node tooling/private/reader.ts
step "addons" node tooling/private/receiver.ts
step "tooling" node tooling/empty.test.ts
`);
  put('tooling/gate/run.mjs','if (step.name === "addons" && plan.includes("profile")) e.NTS_ADDON_EMITTED = "output";');
  put('tooling/gate/tooling-test-exclusions.json','[]');put('tooling/empty.test.ts','');put('tooling/private/receiver.ts','');
  put('tooling/gate/reader-inputs/main.ts','export const directoryMembership=url=>url;export const optionalFile=url=>url;');
  put('tooling/private/reader.ts',"import {directoryMembership,optionalFile} from '../gate/reader-inputs/main.ts';directoryMembership(new URL('../../docs/data/',import.meta.url));optionalFile(new URL('../../docs/candidate.md',import.meta.url));");
  put('docs/data/existing.md','prose');
  const env=fixtureEnvironment(t);
  for(const args of [['init','--quiet'],['add','.']]){const result=spawnTest('git',gitArguments(args),{cwd:root,env,encoding:'utf8'});assert.equal(result.status,0,result.stderr);}
  const script=`import {owed,gateSteps,inputMetadataDeclarations} from ${JSON.stringify(new URL('./owed.mjs',import.meta.url).href)};
console.log(JSON.stringify({steps:gateSteps(owed([{path:'docs/data/new.md',added:true}])),metadata:inputMetadataDeclarations()}));`;
  const result=spawnTest(process.execPath,['--input-type=module','-e',script],{cwd:root,env,encoding:'utf8'});
  assert.equal(result.status,0,result.stdout+result.stderr);const value=JSON.parse(result.stdout);
  for(const step of ['profile','addons']){
    assert.ok(value.steps.includes(step),step+' remains an actual structural subject');
    assert.ok([...value.metadata.memberships,...value.metadata.optionalFiles].every((/** @type {{steps:string[]}} */ fact)=>fact.steps.includes(step)),step+' is retained in metadata provenance');
  }
});

test('fixed-config type checks retain matched precision, metadata fallback and runner handover without nearest discovery',async t=>{
  const root=mkdtempSync(join(tmpdir(),'owed-project-facts-'));t.after(()=>rmSync(root,{recursive:true,force:true}));
  const put=(/** @type {string} */ path,/** @type {string} */ text)=>{mkdirSync(join(root,path,'..'),{recursive:true});writeFileSync(join(root,path),text);};
  put('Cargo.toml','[package]\nname="project-facts"\nversion="0.0.0"\nedition="2021"\n');put('src/lib.rs','');
  put('tooling/gate/all.sh',`#!/bin/sh
if [ "$1" = --list ]; then printf '%s\\n' profile addons tooling; exit; fi
step "profile" node tooling/private/reader.ts
step "addons" node tooling/private/receiver.ts
step "tooling" node tooling/empty.test.ts
`);
  put('tooling/gate/run.mjs','if (step.name === "addons" && plan.includes("profile")) e.NTS_ADDON_EMITTED = "output";');
  put('tooling/gate/tooling-test-exclusions.json','[]');put('tooling/empty.test.ts','');put('tooling/private/receiver.ts','');
  // This consumer checks a literal config. It never resolves a file through
  // the oracle's nearest-config lookup; that compiled role has its own lookup controls.
  put('tooling/gate/reader-inputs/main.ts','export const projectConfig=url=>({kind:"project-config",role:"type-check",url});');
  put('tooling/private/reader.ts',"import {projectConfig} from '../gate/reader-inputs/main.ts';projectConfig(new URL('../../docs/data/tsconfig.json',import.meta.url),'type-check');projectConfig(new URL('../census/data/tsconfig.json',import.meta.url),'type-check');");
  for(const prefix of ['docs/data','tooling/census/data']){
    put(prefix+'/tsconfig.json','{"include":["src/**/*.ts"]}');put(prefix+'/src/main.ts','export const value=1;');put(prefix+'/src/new.ts','export const added=1;');
    put(prefix+'/src/notes.md','old prose');put(prefix+'/src/unexecuted.mjs','export const value=1;');
  }
  put('docs/data/src/gone.ts','interface RemovedGlobal { value: number }');
  put('docs/data/src/before-name.ts','interface RenamedGlobal { value: number }');
  put('docs/data/src/removed/child.ts','interface RemovedDirectoryGlobal { value: number }');
  put('docs/data/src/ignored.tsv','ignored compiler input');
  for(const [name,text]of Object.entries({'gone.ts':'interface RemovedAliasedGlobal { value: number }','before.ts':'interface RenamedAliasedGlobal { value: number }','keep.ts':'export {};','removed/child.ts':'export {};','ignored.tsv':'ignored'}))put('docs/data/physical/'+name,text);
  symlinkSync('alias2',join(root,'docs/data/source-alias'));symlinkSync('physical',join(root,'docs/data/alias2'));
  put('docs/data/target.md','target prose');put('docs/data/directory/child.md','child');
  symlinkSync('target.md',join(root,'docs/data/relay'));
  symlinkSync('../relay',join(root,'docs/data/src/alias'));
  put('docs/data/real-configs/base.json','{}');symlinkSync('real-configs',join(root,'docs/data/configs'));
  put('docs/data/tsconfig.json','{"extends":"./configs/base.json","include":["src/**/*.ts","source-alias/**/*.ts"]}');
  const env=fixtureEnvironment(t);
  for(const args of [['init','--quiet'],['add','.'],['-c','user.name=selector control','-c','user.email=control@example.invalid','commit','-qm','committed Program roots']]){const result=spawnTest('git',gitArguments(args),{cwd:root,env,encoding:'utf8'});assert.equal(result.status,0,result.stderr);}
  rmSync(join(root,'docs/data/src/gone.ts'));put('docs/data/src/gone.md','interface RemovedGlobal { value: number }');
  renameSync(join(root,'docs/data/src/before-name.ts'),join(root,'docs/data/src/after-name.ts'));
  rmSync(join(root,'docs/data/src/removed'),{recursive:true});rmSync(join(root,'docs/data/src/ignored.tsv'));
  rmSync(join(root,'docs/data/physical/gone.ts'));renameSync(join(root,'docs/data/physical/before.ts'),join(root,'docs/data/physical/after.ts'));
  rmSync(join(root,'docs/data/physical/removed'),{recursive:true});rmSync(join(root,'docs/data/physical/ignored.tsv'));
  const script=`import {owed,gateSteps,inputMetadataDeclarations} from ${JSON.stringify(new URL('./owed.mjs',import.meta.url).href)};
const select=changes=>{const rules=owed(changes);return {steps:gateSteps(rules),fallback:rules.some(row=>row.fallback),facts:rules.filter(row=>row.name.includes(' read by ')).map(row=>row.name),programRules:rules.filter(row=>row.name.includes(' read by ')||row.name==='an input to what a gate step runs').map(row=>({name:row.name,paths:row.paths,steps:row.steps}))};};
const first=inputMetadataDeclarations();for(const row of first.observations){row.steps.length=0;row.context.entry='mutated';if(row.observation.value&&typeof row.observation.value==='object'&&'files' in row.observation.value)row.observation.value.files.length=0;}
console.log(JSON.stringify({edit:select([{path:'docs/data/src/notes.md',before:'old prose',after:'new prose',sameMode:true}]),
targetEdit:select([{path:'docs/data/target.md',before:'target prose',after:'new prose',sameMode:true}]),
retarget:select([{path:'docs/data/src/alias',before:'../relay',after:'../directory',sameMode:true}]),
relay:select([{path:'docs/data/relay',before:'target.md',after:'directory',sameMode:true}]),
targetRemoved:select([{path:'docs/data/target.md',deleted:true}]),
physicalConfig:select([{path:'docs/data/real-configs/base.json',before:'// old\\n{}\\n',after:'// new\\n{}\\n',sameMode:true}]),
configAlias:select([{path:'docs/data/configs',before:'real-configs',after:'directory',sameMode:true}]),
includeChange:select([{path:'docs/data/tsconfig.json',before:'{"include":["src/main.ts"]}',after:'{"include":["src/**/*.ts"]}',sameMode:true}]),
matching:select([{path:'docs/data/src/new.ts',added:true}]),
deletedMatch:select([{path:'docs/data/src/gone.ts',deleted:true}]),
renamedMatch:select([{path:'docs/data/src/before-name.ts',deleted:true},{path:'docs/data/src/after-name.ts',added:true}]),
deletedIgnored:select([{path:'docs/data/src/ignored.tsv',deleted:true}]),
deletedDirectory:select([{path:'docs/data/src/removed',deleted:true}]),
deletedAlias:select([{path:'docs/data/physical/gone.ts',deleted:true}]),
renamedAlias:select([{path:'docs/data/physical/before.ts',deleted:true},{path:'docs/data/physical/after.ts',added:true}]),
deletedAliasIgnored:select([{path:'docs/data/physical/ignored.tsv',deleted:true}]),
deletedAliasDirectory:select([{path:'docs/data/physical/removed',deleted:true}]),
add:select([{path:'docs/data/src/new.md',added:true}]),removed:select([{path:'docs/data/src/notes.md',deleted:true}]),
renamed:select([{path:'docs/data/src/notes.md',deleted:true},{path:'docs/data/src/new.md',added:true}]),
nearer:select([{path:'docs/data/src/tsconfig.json',added:true}]),
config:select([{path:'docs/data/tsconfig.json',before:'// old\\n{"include":["src/**/*.ts"]}\\n',after:'// new\\n{"include":["src/**/*.ts"]}\\n',sameMode:true}]),
unknown:select([{path:'tooling/census/data/src/unexecuted.mjs',sameMode:true}]),metadata:inputMetadataDeclarations()}));`;
  const result=spawnTest(process.execPath,['--input-type=module','-e',script],{cwd:root,env,encoding:'utf8'});
  assert.equal(result.status,0,result.stdout+result.stderr);const value=JSON.parse(result.stdout);
  for(const step of ['profile','addons']){
    assert.ok(!value.edit.steps.includes(step),'prose bytes do not change a directory answer');
    assert.ok(!value.targetEdit.steps.includes(step),'followed target prose does not change an entries answer');
    for(const key of ['config','includeChange','physicalConfig','configAlias','matching'])assert.ok(value[key].steps.includes(step),key+' retains '+step);
    for(const key of ['add','removed','renamed','nearer','retarget','relay','targetRemoved'])assert.ok(!value[key].steps.includes(step),key+' is outside the fixed Program match: '+step);
    assert.ok(value.metadata.observations.every((/** @type {{steps:string[]}} */ row)=>row.steps.includes(step)),step+' survives in typed provenance');
  }
  assert.ok(value.unknown.fallback,'enumeration never supplies placement for an unexecuted utility');
  assert.ok(value.metadata.observations.some((/** @type {import('./module-closure.ts').ReaderObservation} */ row)=>row.observation.kind==='fileExists'&&row.observation.value===false));
  assert.ok(value.metadata.observations.some((/** @type {import('./module-closure.ts').ReaderObservation} */ row)=>row.observation.kind==='readlink'&&row.observation.path===join(root,'docs/data/relay')&&row.causes.some(cause=>cause.kind==='entries'&&cause.path===join(root,'docs/data/src'))));
  await t.test('deleted matched TypeScript roots retain their consumers',()=>{
    for(const step of ['profile','addons'])assert.ok(value.deletedMatch.steps.includes(step),'deletedMatch retains '+step);
    assert.ok(!value.deletedMatch.fallback);assert.ok(value.deletedMatch.facts.includes('project matches read by tooling/private/reader.ts'));
  });
  await t.test('renamed matched TypeScript roots retain both paths',()=>{
    for(const path of ['docs/data/src/before-name.ts','docs/data/src/after-name.ts'])for(const step of ['profile','addons'])
      assert.ok(value.renamedMatch.programRules.some((/** @type {{paths:string[],steps:string[]}} */ row)=>row.paths.includes(path)&&row.steps.includes(step)),path+' retains '+step);
    assert.ok(!value.renamedMatch.fallback);
  });
  await t.test('deleted ignored TSVs add no Program consumers',()=>{
    for(const step of ['profile','addons'])assert.ok(!value.deletedIgnored.steps.includes(step));
    assert.ok(!value.deletedIgnored.fallback);
  });
  await t.test('deleted matched directories retain their consumers',()=>{
    for(const step of ['profile','addons'])assert.ok(value.deletedDirectory.steps.includes(step),'deletedDirectory retains '+step);
    assert.ok(!value.deletedDirectory.fallback);assert.ok(value.deletedDirectory.facts.includes('project matches read by tooling/private/reader.ts'));
  });
  await t.test('deleted physical matches through an alias chain retain their consumers',()=>{
    for(const step of ['profile','addons'])assert.ok(value.deletedAlias.steps.includes(step),'deletedAlias retains '+step);
    assert.ok(!value.deletedAlias.fallback);assert.ok(value.deletedAlias.facts.includes('project matches read by tooling/private/reader.ts'));
  });
  await t.test('renamed physical matches through an alias chain retain both paths',()=>{
    for(const path of ['docs/data/physical/before.ts','docs/data/physical/after.ts'])for(const step of ['profile','addons'])
      assert.ok(value.renamedAlias.programRules.some((/** @type {{paths:string[],steps:string[]}} */ row)=>row.paths.includes(path)&&row.steps.includes(step)),path+' retains '+step);
    assert.ok(!value.renamedAlias.fallback);
  });
  await t.test('deleted ignored physical TSVs through an alias chain add no Program consumers',()=>{
    for(const step of ['profile','addons'])assert.ok(!value.deletedAliasIgnored.steps.includes(step));
    assert.ok(!value.deletedAliasIgnored.fallback);
  });
  await t.test('deleted physical directories through an alias chain retain their consumers',()=>{
    for(const step of ['profile','addons'])assert.ok(value.deletedAliasDirectory.steps.includes(step),'deletedAliasDirectory retains '+step);
    assert.ok(!value.deletedAliasDirectory.fallback);
  });
});

test('committed CLI questions retain native matched deletions and ignore TSV deletions',async t=>{
  const owner=new URL('./owed.mjs',import.meta.url).href;
  const env=fixtureEnvironment(t);
  /** @type {[string,string][]} */
  const variants=[['matched','gone.ts'],['ignored','ignored.tsv']];
  for(const [kind,name]of variants){
    const root=mkdtempSync(join(tmpdir(),'owed-committed-project-'));t.after(()=>rmSync(root,{recursive:true,force:true}));
    const put=(/** @type {string} */ path,/** @type {string} */ text)=>{mkdirSync(join(root,path,'..'),{recursive:true});writeFileSync(join(root,path),text);};
    const git=(/** @type {string[]} */ args)=>{const result=spawnTest('git',gitArguments(args),{cwd:root,env,encoding:'utf8'});assert.equal(result.status,0,result.stdout+result.stderr);return result.stdout;};
    put('Cargo.toml','[package]\nname="committed-project"\nversion="0.0.0"\nedition="2021"\n');put('src/lib.rs','');
    put('tooling/gate/all.sh',`#!/bin/sh
if [ "$1" = --list ]; then printf '%s\\n' profile addons tooling; exit; fi
step "profile" node tooling/private/reader.ts
step "addons" node tooling/private/receiver.ts
step "tooling" node tooling/empty.test.ts
`);
    put('tooling/gate/run.mjs','if (step.name === "addons" && plan.includes("profile")) e.NTS_ADDON_EMITTED = "output";');
    put('tooling/gate/tooling-test-exclusions.json','[]');put('tooling/empty.test.ts','');put('tooling/private/receiver.ts','');
    put('tooling/gate/reader-inputs/main.ts','export const projectConfig=url=>({kind:"project-config",role:"type-check",url});');
    put('tooling/private/reader.ts',"import {projectConfig} from '../gate/reader-inputs/main.ts';projectConfig(new URL('../../docs/data/tsconfig.json',import.meta.url),'type-check');");
    put('docs/data/tsconfig.json','{"include":["src/**/*.ts"]}');put('docs/data/src/main.ts','export const value=1;');
    put('docs/data/src/gone.ts','interface RemovedGlobal { value: number }');put('docs/data/src/ignored.tsv','ignored compiler input');
    // This private fixture has only three steps. Isolate the production CLI's
    // change selection from the unrelated full-catalogue preflight; every
    // argument, Git read, native query and printed obligation remains real.
    put('preflight.mjs',`import {registerHooks} from 'node:module';
registerHooks({load(url,context,next){const loaded=next(url,context);if(url!==${JSON.stringify(owner)})return loaded;
const text=String(loaded.source),needle='const broken=selfTest(trust);';if(!text.includes(needle))throw Error('missing fixture preflight boundary');
return {...loaded,source:text.replace(needle,'const broken=null;')};}});`);
    git(['init','--quiet']);git(['add','.']);git(['-c','user.name=selector control','-c','user.email=control@example.invalid','commit','-qm','committed Program roots']);
    rmSync(join(root,'docs/data/src',name));git(['add','.']);git(['-c','user.name=selector control','-c','user.email=control@example.invalid','commit','-qm','removed '+name]);
    assert.equal(git(['status','--porcelain']),'');
    for(const args of [['--commit','HEAD'],['--since','HEAD~1']])await t.test(kind+' '+args[0],()=>{
      const result=spawnTest(process.execPath,['--import',join(root,'preflight.mjs'),fileURLToPath(owner),...args],{cwd:root,env,encoding:'utf8'});
      assert.equal(result.status,0,result.stdout+result.stderr);
      const checklist=result.stdout.match(/NTS_GATE_STEPS="([^"]+)"/)?.[1];assert.ok(checklist,result.stdout);
      const steps=checklist.split(' ');
      for(const step of ['profile','addons'])assert.equal(steps.includes(step),kind==='matched',args[0]+' '+kind+' '+step+'\n'+result.stdout);
      assert.equal(result.stdout.includes('project matches read by tooling/private/reader.ts'),kind==='matched',result.stdout);
    });
  }
});

test('the data declaration leaf and its project have an explicit tooling owner',()=>{
  for(const path of ['tooling/gate/reader-inputs/main.ts','tooling/gate/reader-inputs/tsconfig.json']){
    const rule=RULES.find(rule=>rule.name==='reader input declaration ownership');
    assert.ok(rule);assert.ok(rule.when(path),path);assert.deepEqual(rule.steps,['tooling']);
  }
});

test('an unplaced path owes the full gate whether or not the host audit reaches it',t=>{
  const root=mkdtempSync(join(tmpdir(),'nts-host-closure-'));t.after(()=>rmSync(root,{recursive:true,force:true}));
  for(const directory of ['tooling/conformance','compiler','runtime'])mkdirSync(join(root,directory),{recursive:true});
  const paths=['unplaced-audited.ts','unplaced-outside-audit.ts'].map(name=>['tooling','conformance',name].join('/'));
  for(const path of paths)writeFileSync(join(root,path),'export const value=1;');
  writeFileSync(join(root,'tooling/entry.test.ts'),"import './conformance/unplaced-audited.ts';");
  const audit=auditTestHost(root,{}),members=audit.closures[0].modules;
  assert.ok(members.includes(paths[0]));assert.ok(!members.includes(paths[1]));
  for(const path of paths){
    const rules=owed([{path,added:true}]);
    assert.ok(rules.some(rule=>rule.full),path+' retains the unknown-path obligation');
    assert.ok(gateSteps(rules).includes('test-host'),path+' also owes the supplemental audit');
  }
});

test('module data strings add no reach and cannot place unknown paths', t => {
  const root = mkdtempSync(join(tmpdir(), 'owed-inferred-inputs-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const put = (/** @type {string} */ path, /** @type {string} */ text) => { mkdirSync(join(root, path, '..'), { recursive: true }); writeFileSync(join(root, path), text); };
  const env = fixtureEnvironment(t);
  /** @param {...string} args */
  const git = (...args) => {
    const result = spawnSync('git', gitArguments(args), { cwd: root, env, encoding: 'utf8' });
    assert.equal(result.status, 0, result.stdout + result.stderr);
  };
  put('Cargo.toml', '[package]\nname="selector-fixture"\nversion="0.0.0"\nedition="2021"\n');
  put('src/lib.rs', '');
  put('tooling/gate/all.sh', '#!/bin/sh\nif [ "$1" = --list ]; then printf "%s\\n" tooling proof; exit; fi\nstep "tooling" node tooling/runner.ts\nstep "proof" node tooling/census/exact.ts tooling/census/partial{a,b}.ts tooling/data\n');
  put('tooling/gate/run.mjs', '');
  put('tooling/gate/tooling-test-exclusions.json', '[]');
  put('tooling/runner.ts', '');
  put('tooling/entry.test.ts', '');
  put('tooling/census/basename.test.ts', '');
  put('tooling/census/exact.ts', 'import "./dependency.ts";\n');
  put('tooling/census/dependency.ts', '');
  put('tooling/data/program.ts', "const applicationAsset=new URL('./absent.bin',import.meta.url);\n");
  const unknown = ['tooling/census/fixtures/unknown-worker.ts', 'tooling/census/data-only.ts', 'tooling/unplaced/unknown.ts', 'tooling/census/partial', 'tooling/census/tsconfig.json'];
  for (const path of [...unknown, 'runtime/chromium/host/host.c', 'tooling/chromium/args.gn', 'tooling/conformance/check.sh']) put(path, '');
  git('init', '--quiet', '--initial-branch=main');
  git('add', 'tooling/data/program.ts');
  const paths = [...unknown, 'tooling/census/exact.ts', 'tooling/census/dependency.ts', 'tooling/data/program.ts', 'runtime/chromium/host/host.c', 'tooling/chromium/args.gn', 'tooling/conformance/check.sh'];
  /** @returns {{path:string, full:boolean, steps:string[], reach:string[]}[]} */
  const snapshot = () => {
    const script = `import {owed,gateSteps,stepInputs,covering} from ${JSON.stringify(new URL('./owed.mjs', import.meta.url).href)};
      const paths=${JSON.stringify(paths)};
      process.stdout.write(JSON.stringify(paths.map(path=>{const rules=owed([{path,added:true}]);return {path,full:rules.some(r=>r.full),steps:gateSteps(rules),reach:[...covering(stepInputs(),path)]};})));`;
    const result = spawnSync(process.execPath, ['--input-type=module', '-e', script], { cwd: root, env, encoding: 'utf8' });
    assert.equal(result.status, 0, result.stdout + result.stderr);
    return JSON.parse(result.stdout);
  };
  const before = snapshot();
  put('tooling/census/basename.test.ts', "const fixtureProject='tsconfig.json';\n");
  const basename = snapshot().find(row => row.path === 'tooling/census/tsconfig.json');
  assert.ok(basename, 'the private basename has a measured selection');
  assert.ok(!basename.reach.includes('tooling'), 'a quoted basename is data, not a reader declaration');
  assert.ok(basename.full, 'a quoted basename cannot place private fixture data');
  // The exact literal that broke #722 is data owned by this private fixture.
  put('tooling/entry.test.ts', 'const config={exclude:["${configDir}/tooling/**/*"]};\nconst ancestor="tooling/census/fixtures";\nconst body="import \'./census/data-only.ts\'";\n');
  const after = snapshot();
  for (const path of unknown) {
    assert.ok(before.find(row => row.path === path)?.full, path);
    const row = after.find(row => row.path === path);
    assert.ok(row);
    assert.ok(!row.reach.includes('tooling'), path + ' is not read by fixture text');
    assert.ok(row.full, path + ' retained its full fallback');
  }
  for (const path of ['tooling/census/exact.ts', 'tooling/census/dependency.ts', 'tooling/data/program.ts']) {
    const row = after.find(row => row.path === path);
    assert.ok(row);
    assert.equal(row.full, false, path + ' is a declared entry or static dependency');
    assert.ok(row.steps.includes('proof'));
  }
  for (const path of ['runtime/chromium/host/host.c', 'tooling/chromium/args.gn', 'tooling/conformance/check.sh']) {
    const old = before.find(row => row.path === path), next = after.find(row => row.path === path);
    assert.ok(old && next);
    assert.equal(next.full, old.full, path + ' keeps its ordinary placement');
    superset(next.steps, old.steps, path + ' keeps every ordinary obligation');
  }
});

test('each program consumer owes one shared producer before native execution',()=>{
  // The consumers are the step rows that need the producer, listed nowhere else.
  const consumers=programOracleConsumers(STEPS);
  assert.deepEqual([...consumers].sort(),['bench-agree','examples','jvm','launch-agree','llvm','llvm-rc','outcomes','rc']);
  for(const step of consumers){
    assert.deepEqual(gateSteps([{precise:true,steps:[step]}]),['program-oracles',step]);
    assert.deepEqual(gateSteps([{precise:true,steps:['program-oracles',step]}]),['program-oracles',step]);
  }
});

for(const launcher of ['direct','sh','py'])test(`a ${launcher} JavaScript entry retains data without traversing it as host code`,t=>{
  const root=mkdtempSync(join(tmpdir(),'owed-launcher-'));t.after(()=>rmSync(root,{recursive:true,force:true}));
  const put=(/** @type {string} */ path,/** @type {string} */ text)=>{mkdirSync(join(root,path,'..'),{recursive:true});writeFileSync(join(root,path),text);};
  put('Cargo.toml','[package]\nname="launcher-fixture"\nversion="0.0.0"\nedition="2021"\n');put('src/lib.rs','');
  const command=launcher==='direct'?'node tooling/private/entry.ts':`${launcher==='sh'?'bash':'python'} tooling/launcher.${launcher}`;
  put('tooling/gate/all.sh',`#!/bin/sh\nif [ "$1" = --list ]; then printf '%s\\n' proof; exit; fi\nstep "proof" ${command}\n`);
  put('tooling/gate/run.mjs','');put('tooling/gate/tooling-test-exclusions.json','[]');
  put('tooling/empty.test.ts','');
  put('tooling/launcher.'+launcher,launcher==='sh'?'node tooling/private/entry.ts\n':"import subprocess\nsubprocess.run(['node', 'tooling/private/entry.ts'])\n");
  put('tooling/private/entry.ts',"export * from './middle.ts';\n");
  put('tooling/private/middle.ts',"import {dataDirectory} from '../gate/reader-inputs/main.ts';const leaf=new URL('./payload.bin',import.meta.url);const data=dataDirectory(new URL('./data/',import.meta.url));\n");
  put('tooling/private/payload.bin',"non-module leaf: 'tooling/census/not-an-input.ts'\n");
  put('tooling/gate/reader-inputs/main.ts','export const dataDirectory=url=>url;');
  put('tooling/private/data/case.ts',"const note='tooling/census/not-an-input.ts';\n");
  put('tooling/census/not-an-input.ts','');
  const env=fixtureEnvironment(t);
  for(const args of [['init','--quiet','--initial-branch=main'],['add','.']]){const result=spawnTest('git',gitArguments(args),{cwd:root,env,encoding:'utf8'});assert.equal(result.status,0,result.stderr);}
  const script=`import {stepInputs,covering,owed} from ${JSON.stringify(new URL('./owed.mjs',import.meta.url).href)};
const path='tooling/private/payload.bin',inputs=stepInputs();console.log(JSON.stringify({reach:[...covering(inputs,path)],data:[...covering(inputs,'tooling/private/data/case.ts')],unexpected:[...covering(inputs,'tooling/census/not-an-input.ts')],full:owed([{path,added:true}]).some(row=>row.full)}));`;
  const result=spawnTest(process.execPath,['--input-type=module','-e',script],{cwd:root,env,encoding:'utf8'});
  assert.equal(result.status,0,result.stdout+result.stderr);
  const row=JSON.parse(result.stdout);assert.ok(row.reach.includes('proof'));assert.ok(row.data.includes('proof'));
  assert.ok(!row.unexpected.includes('proof'),'a declared corpus does not turn its data strings into host readers');
  assert.equal(row.full,launcher!=='direct','a parsed continuation cannot turn an inferred launch into placement');
});

test('each TypeScript backend owes its shared reference exactly once',()=>{
  for(const steps of [['typescript-c'],['typescript-llvm'],['typescript-jvm'],['typescript-c','typescript-llvm','typescript-jvm']]){
    const selected=gateSteps([{precise:true,steps}]);
    assert.deepEqual(selected,['typescript-oracles',...steps]);
  }
  assert.deepEqual(gateSteps([{precise:true,steps:['tooling']}]),['tooling']);
  assert.deepEqual(gateSteps([{precise:true,steps:['typescript-oracles','typescript-c']}]),['typescript-oracles','typescript-c']);
});

test("the immutable Node input selector retains the gate-inputs' full reach",()=>{
  const expected=stepsFor('tooling/inputs/link.sh');
  for(const path of ['tooling/inputs/node-inputs.ts','tooling/inputs/node-inputs.json','tooling/inputs/node-inputs.test.ts','tooling/inputs/node-inputs-test-fixture.ts'])
    for(const added of [false,true])assert.deepEqual(changeOwes([{path,added}]),expected,path);
});

test("every new or changed program fixture owes the complete native capture invariant",()=>{
  for(const added of [false,true]) for(const path of ['tests/programs/a-deep-base-keeps-its-physical-storage/src/main.ts','tests/programs/another/tsconfig.json']) {
    assert.ok(changeOwes([{path,added}]).includes('frontend-tsrs'),path);
  }
});
/** What a landing runs when it owes the full gate: every step but the wide ones. */
const landing = () => allSteps().filter((s) => !WIDE.has(s));

test("the rule self-test rejects missing successors, current keys and unexplained retirements", () => {
  const { STEP_SUCCESSORS } = policy;
  assert.ok(STEP_SUCCESSORS, "the endpoint policy declares its step successors");
  try {
    STEP_SUCCESSORS.retired = { steps: ["missing-successor"] };
    assert.match(selfTest(), /successor.*missing-successor/);
    STEP_SUCCESSORS.retired = { steps: [] };
    assert.match(selfTest(), /retir.*reason/);
    delete STEP_SUCCESSORS.retired;
    STEP_SUCCESSORS.build = { steps: ["build"] };
    assert.match(selfTest(), /successor.*build.*current/);
  } finally {
    delete STEP_SUCCESSORS.retired;
    delete STEP_SUCCESSORS.build;
  }
  assert.equal(selfTest(), null);
});
/**
 * What the rules reach, the wide steps included: a landing runs the core of it
 * and the full run the rest, so a claim of reach is a claim about the rules.
 */
const reachOf = (rules) => {
  const named = rules.some((r) => r.full) ? allSteps() : rules.flatMap((r) => r.steps);
  return [...new Set([...gateSteps(rules), ...named.filter((s) => WIDE.has(s))])];
};
const reach = (...paths) => reachOf(owed(paths.map((path) => ({ path, added: false }))));
const changeReach = (changes) => reachOf(owed(changes));
const superset = (got, want, what) => {
  for (const s of want) assert.ok(got.includes(s), `${what} should owe ${s}; owes ${got.join(" ")}`);
};
const full = () => stepsFor("no/rule/matches/this.txt");
const everyChangeSteps = () => {
  const rules=owed([{path:"tooling/gate/times.tsv",added:false}]).filter(rule=>rule.name==="every change");
  assert.equal(rules.length,1,"derive standing policy from its own rule, independently of the queried file's readers");
  return [...gateSteps(rules)].sort();
};

test("unplaced ECMAScript providers keep their declared reach beside inferred readers", t => {
  const inputs = stepInputs(), path = "runtime/ecmascript", previous = inputs.get(path);
  t.after(() => previous === undefined ? inputs.delete(path) : inputs.set(path, previous));
  inputs.set(path, new Set([...(previous ?? []), "tooling"]));
  for (const added of [false, true]) {
    const rules = owed([{path:"runtime/ecmascript/unplaced-provider.ts",added}]);
    assert.ok(rules.some(rule => rule.name === "unplaced ECMAScript provider definitions" && rule.full));
    superset(gateSteps(rules), ["build", "tests", "types"], "the provider's compiled consumers");
  }
  assert.ok(!owed([{path:"runtime/ecmascript/src/json/json.ts",added:false}]).some(rule => rule.full));
  assert.ok(!owed([{path:"runtime/ecmascript/tools/icu.ts",added:false}]).some(rule => rule.full));
});

test("a quoted runtime/* fixture alias does not make tooling read the Chromium runtime", t => {
  const config = {compilerOptions:{paths:{"@nts/runtime/*":["runtime/*"]}}};
  const inputs = stepInputs(), paths = globSync(config.compilerOptions.paths["@nts/runtime/*"][0]);
  assert.ok(paths.includes("runtime/chromium"), "the inferred scanner expands this fixture data");
  const previous = paths.map(path => [path, inputs.get(path)]);
  t.after(() => {for(const [path, steps] of previous)steps === undefined ? inputs.delete(path) : inputs.set(path, steps);});
  const actualReader = [...stepsFor("tooling/chromium/processes.ts")].sort();
  assert.ok(actualReader.includes("tooling"), "the real Chromium test helper remains a tooling input");
  const assets = ["runtime/chromium/host/host.c", "runtime/chromium/adapter/dom_bridge.cc", "runtime/chromium/examples/todo/main.ts"];
  const changes = assets.flatMap(path => [false, true].map(added => ({path, added})));
  const ordinary = changes.map(change => ({change, steps: gateSteps(owed([change]))}));
  for(const path of paths)inputs.set(path, new Set([...(inputs.get(path) ?? []), "tooling"]));
  for(const {change, steps} of ordinary) {
    const rules = owed([change]);
    assert.deepEqual(gateSteps(rules), steps, change.path);
    assert.ok(!steps.includes("tooling"), change.path);
    assert.ok(rules.some(rule => rule.name === "the Chromium runtime"));
  }
  assert.deepEqual([...stepsFor("tooling/chromium/processes.ts")].sort(), actualReader);
  superset(changeReach([{path:"runtime/chromium/dom/types/dom-idl.d.ts",added:false}]), ["blockers", "integrity", "interop"], "the actual DOM corpus readers");
});

test("the real Chromium runtime readers are complete", () => {
  const listed = spawnSync("git", gitArguments(["ls-files", "-z", "--", "runtime/chromium"]), {env:testEnvironment(),encoding:"utf8"});
  assert.equal(listed.status, 0, listed.stderr);
  const paths = listed.stdout.split("\0").filter(Boolean);
  assert.ok(paths.length > 0, "the real Chromium runtime inventory is empty");
  const declaration = RULES.find(rule => rule.name === "the Chromium runtime").stepReaders;
  const inputs = stepInputs();
  const conservative = policy.inputDirectoryDeclarations().filter(row => row.kind === 'conservative');
  for(const path of paths) {
    const declared = declaration(path);
    assert.ok(Array.isArray(declared), `no direct-reader declaration for ${path}`);
    // Data strings cannot add a host reader. Every remaining edge must come
    // from the complete production reader declaration.
    const allowed = new Set(declared);
    // The explicit direct-reader override remains separate from independently
    // declared conservative byte readers, as in owed's actual precision merge.
    for(const row of conservative)if(path===row.directory||path.startsWith(row.directory+'/'))
      for(const step of row.steps)allowed.add(step);
    const unexpected = [...covering(inputs, path)].filter(step => !allowed.has(step));
    assert.deepEqual(unexpected, [], `a new reader of runtime/chromium: update the Chromium runtime's stepReaders (${path}: ${unexpected.join(" ")})`);
  }
  assert.ok(conservative.some(row=>row.reader==='compiler/codegen/c/tests/foreign_window.rs'&&row.directory==='runtime/chromium/dom/types'&&row.steps.includes('tests')));
  assert.ok(stepsFor('runtime/chromium/dom/types/dom-testing.d.ts').includes('tests'));
});

test("a leaf tooling change owes the cheap tree checks and only the test files that reach it",()=>{
  const rules=owed([{path:"tooling/gate/rank-slice-writers.ts",added:false}]),steps=gateSteps(rules);
  for(const step of ["old-paths","test-host","tooling-types","tooling"])assert.ok(steps.includes(step),step);
  for(const step of [...policy.RUST_STEPS,"gate-inputs"])assert.ok(!steps.includes(step),"a tooling leaf owes no "+step+": "+steps.join(" "));
  const files=policy.toolingOwed(rules);
  assert.ok(Array.isArray(files),"a narrowed scope, not the whole suite");
  assert.ok(files.includes("tooling/gate/rank-slice-writers.test.ts")&&files.length<20,files.join(" "));
  // A changed or new test file owes itself, never the whole suite.
  for(const added of [false,true]){
    const own=policy.toolingOwed(owed([{path:"tooling/gate/rank-slice-writers.test.ts",added}]));
    assert.ok(Array.isArray(own)&&own.includes("tooling/gate/rank-slice-writers.test.ts"),String(own));
  }
  // A new test owes itself and the lint step that reads every test file.
  const freshRules=owed([{path:"tooling/gate/new-leaf.test.ts",added:true}]);
  assert.deepEqual(policy.toolingOwed(freshRules),["tooling/gate/new-leaf.test.ts"]);
  assert.ok(gateSteps(freshRules).includes("test-timing"),gateSteps(freshRules).join(" "));
  // Control: an ordinary module is no test code, so it owes no timing lint.
  assert.ok(!steps.includes("test-timing"),steps.join(" "));
});

test("a whole-tree lint that reads files as data owes its step for a fixture module or a test file it scans",()=>{
  // #1143 went red on the timing lint alone after a fixture module gained
  // sleep loops: the lint reads every test file and fixture module as data.
  for(const path of ["tooling/landing/run-fixture.ts","tooling/landing/queue.test.ts","tooling/gate/new-scanned.test.ts"]){
    const rules=owed([{path,added:path.includes("new-")}]),files=policy.toolingOwed(rules);
    assert.ok(gateSteps(rules).includes("test-timing"),path+": "+gateSteps(rules).join(" "));
    assert.ok(Array.isArray(files)&&!files.includes("tooling/gate/test-timing.test.ts"),path+" owes the step, not the lint's unit tests: "+String(files));
  }
});

test("every whole-tree lint that scans tests or fixtures as data stays owed for any test or fixture change, in the mode the landing reads",()=>{
  // The timing lint is the test-timing step; the host and source audits are
  // the test-host step; the Rust layout lint runs first in the tests step.
  const accepted=rustSelectorTrust(fileURLToPath(new URL("../..",import.meta.url)));
  for(const change of [{path:"tooling/gate/rank-slice-writers.test.ts",added:false},{path:"tooling/gate/new-guarded.test.ts",added:true},{path:"tooling/landing/run-fixture.ts",added:false}]){
    const path=change.path,changes=[{...change,deleted:false}],mode=policy.corpusMode(changes,accepted);
    assert.equal(mode,"declared",path+" is a tooling-only change");
    const rules=owed(changes,{...accepted,corpusProjects:mode});
    assert.ok(gateSteps(rules).includes("test-host"),path+" owes the host and source audits");
    assert.ok(gateSteps(rules).includes("test-timing"),path+" owes the timing lint");
  }
  for(const path of ["compiler/core/tests/integration.rs","tests/programs/arith/src/main.ts"]){
    const changes=[{path,added:false,deleted:false}];
    assert.equal(policy.corpusMode(changes,accepted),"checked",path+" is in the corpus region");
    // The checked graph of the real tree: every corpus Program built, and each read inside the region.
    const steps=gateSteps(owed(changes,{...accepted,corpusProjects:"checked"}));
    assert.ok(steps.includes("test-host"),path+" owes the host and source audits");
    if(path.endsWith(".rs"))assert.ok(steps.includes("tests"),path+" owes the tests step, which checks the layout first");
  }
  // Control: a module no lint scans owes neither the lint nor its tests.
  const controlRules=owed([{path:"tooling/landing/rerun.ts",added:false,deleted:false}],{...accepted,corpusProjects:"declared"}),control=policy.toolingOwed(controlRules);
  assert.ok(!gateSteps(controlRules).includes("test-timing"),gateSteps(controlRules).join(" "));
  assert.ok(Array.isArray(control)&&!control.includes("tooling/gate/test-timing.test.ts"),String(control));
});

test("the timing lint and its reviewed list keep their own narrow reach, outside the runner's",()=>{
  // owed.mjs reads only the lint's path predicate (test-code.ts), so the lint
  // and the reviewed list it checks stay out of the runner's closure.
  for(const path of ["tooling/gate/test-timing-reviewed.ts","tooling/gate/test-timing.ts"]){
    const rules=owed([{path,added:false}]),files=policy.toolingOwed(rules);
    assert.ok(gateSteps(rules).includes("test-timing"),path+" is the step's own command: "+gateSteps(rules).join(" "));
    assert.ok(Array.isArray(files)&&files.includes("tooling/gate/test-timing.test.ts")&&files.length<20,path+": "+String(files));
  }
});

test("a hub module owes every test file that reaches it, and the step's runner owes the whole suite by name",()=>{
  const hub=policy.toolingOwed(owed([{path:"tooling/gate/test-wait.ts",added:false}]));
  assert.ok(Array.isArray(hub)&&hub.length>50,"a hub keeps a file list: "+(Array.isArray(hub)?hub.length:hub));
  assert.ok(hub.length<discoverToolingTests(fileURLToPath(new URL("../..",import.meta.url))).files.length,"a hub is not every file");
  for(const path of ["tooling/gate/tooling-runner.ts","tooling/gate/tooling-file-worker.ts","tooling/gate/tooling-test-runner.ts"]){
    const runner=owed([{path,added:false}]);
    assert.equal(policy.toolingOwed(runner),"all",path+" changes how every file runs");
    assert.ok(runner.some(rule=>rule.name.startsWith("the whole tooling suite")&&/** @type {readonly string[]} */(rule.paths).includes(path)),"the fallback names "+path);
  }
});

test("an undeclared tooling path owes the whole suite by name; a declared one its readers",()=>{
  const unplaced=owed([{path:"tooling/conformance/unplaced-tool.ts",added:true}]);
  assert.ok(unplaced.some(rule=>rule.full&&/** @type {readonly string[]} */(rule.paths).some(path=>path.startsWith("tooling/conformance/unplaced-tool.ts"))),"an undeclared path keeps the full fallback, named");
  assert.equal(policy.toolingOwed(unplaced),"all");
  // A settled rule that owes the step for a tooling path no test reaches
  // names it; the lint's test is not a reader of an ordinary module.
  const helper=owed([{path:"tooling/landing/new-helper.ts",added:true}]);
  assert.ok(!helper.some(rule=>rule.full),"a settled rule places it");
  assert.equal(policy.toolingOwed(helper),"all");
  assert.ok(helper.some(rule=>rule.name.startsWith("the whole tooling suite")&&/** @type {readonly string[]} */(rule.paths).includes("tooling/landing/new-helper.ts")));
  // Control: a module under the same rule that tests import owes just its readers.
  const read=policy.toolingOwed(owed([{path:"tooling/landing/rerun.ts",added:false}]));
  assert.ok(Array.isArray(read)&&read.length<20&&!read.includes("tooling/gate/test-timing.test.ts"),String(read));
  const unread=owed([{path:".github/unread-control.yml",added:true}]);
  assert.equal(policy.toolingOwed(unread),"all");
  assert.ok(unread.some(rule=>rule.name.startsWith("the whole tooling suite")&&/** @type {readonly string[]} */(rule.paths).includes(".github/unread-control.yml")));
  // Control: a rule that names its readers' tests owes just those.
  assert.deepEqual(policy.toolingOwed(owed([{path:"tooling/gate/tooling-slow.json",added:false}])),["tooling/landing/tooling-scope.test.ts"]);
  // Control: the same kind of file, declared by the tests that import it.
  assert.ok(Array.isArray(policy.toolingOwed(owed([{path:"tooling/gate/rank-slice-writers.ts",added:false}]))));
});

test("a Rust input owes build, lints and Rust tests",()=>{
  for(const path of ["tooling/bench/src/main.rs","tooling/cli/src/main.rs","compiler/core/src/lib.rs","Cargo.lock","tooling/bench/Cargo.toml","runtime/c/nts_runtime.h"]){
    const steps=gateSteps(owed([{path,added:false}]));
    for(const step of ["build",...policy.RUST_STEPS])assert.ok(steps.includes(step),path+" owes "+step);
  }
  // The differential crate executes its TypeScript modules: inside the crate,
  // they owe its tests. A module a Rust test's declaration imports owes the tests.
  assert.ok(gateSteps(owed([{path:"tooling/differential/oracle-filesystem.ts",added:false}])).includes("tests"));
  // Control: a module no Rust test reads.
  const leaf=gateSteps(owed([{path:"tooling/gate/rank-slice-writers.ts",added:false}]));
  for(const step of ["build",...policy.RUST_STEPS])assert.ok(!leaf.includes(step),step);
  assert.ok(!gateSteps(owed([{path:"docs/workflow.md",added:false}])).includes("clippy"));
});

test("the direct gate run builds for every step that drives the compiler",()=>{
  for(const step of STEPS){
    if(step.nts)assert.deepEqual(policy.gateRunSteps([step.name]),["build",step.name],step.name);
  }
  assert.deepEqual(policy.gateRunSteps(["typescript-oracles","tooling"],["tooling/bench/build-records.test.ts"]),["typescript-oracles","tooling"]);
  assert.deepEqual(policy.gateRunSteps(["tooling"],["tooling/gate/benchmark-shadow.test.ts"]),["build","tooling"]);
  assert.deepEqual(policy.gateRunSteps(["build","benches"]),["build","benches"]);
});

test("tooling compiler discovery rejects a new ambient compiler reader by name",()=>{
  const file='tooling/bench/new-tooling.test.ts';
  for(const source of ['const compiler = process.env.NTS_BIN;',
    'const {NTS_BIN: compiler} = process.env;',
    'import {env} from "node:process"; const compiler = env["NTS_BIN"];']){
    assert.throws(()=>validateToolingCompilerReads([{file,source}]),/tooling\/bench\/new-tooling\.test\.ts: reads the gate compiler/);
  }
  validateToolingCompilerReads([{file,source:`const fixtureEnv = { NTS_BIN: '/private/compiler' }; const generated = 'process.env.NTS_BIN';`}]);
});

test("the pinned count build keeps active-command's declared Rust test targets without Rust lints",()=>{
  const root=fileURLToPath(new URL('../..',import.meta.url)),trust=rustSelectorTrust(root);
  assert.equal(readDependencyCatalog(trust.dependencyCatalog??null,root).state,"current");
  const path="tooling/gate/active-command.ts",rules=owed([{path,added:false,sameMode:true}],trust);
  const steps=gateSteps(rules),targets=policy.rustOwed(rules);
  assert.ok(steps.includes("tests"));
  assert.ok(!steps.includes("clippy")&&!steps.includes("rustfmt"),steps.join(" "));
  assert.ok(Array.isArray(targets)&&targets.length<policy.rustTargets().all.length,String(targets));
  assert.ok(targets.includes("compiler/frontend-ts/tests/integration.rs"));
  assert.ok(targets.includes("compiler/codegen/jvm/tests/integration.rs"));
});

test("the Rust tests are owed by target through sources and declared Cargo readers",()=>{
  const observations=selectorObservations(),reach=observations.rustReach();
  const targets=(/** @type {string} */ path)=>policy.rustOwed(owed([{path,sameMode:true}],undefined,observations));
  assert.equal(targets("tooling/gate/rank-slice-writers.ts"),null,"a tooling-only change owes no Rust test target");
  const commonPath="compiler/codegen/common/src/lib.rs", common=targets(commonPath);
  assert.ok(Array.isArray(common),"a crate change owes listed targets, not every one");
  for(const target of ["compiler/codegen/common/src/lib.rs","compiler/codegen/common/tests/integration.rs","compiler/codegen/c/tests/integration.rs","tooling/cli/tests/integration.rs"])
    assert.ok(common.includes(target),"compiler/codegen/common owes "+target);
  const frontend="compiler/frontend-ts/tests/integration.rs";
  assert.ok(common.includes(frontend),"frontend_stamp.rs stats conventional Cargo target files and a regular-file stat is content-sensitive");
  assert.ok(observations.graph.rustByteReach.covering(commonPath).has("compiler/frontend-ts/tests/frontend_stamp.rs"));
  for(const target of ["compiler/core/tests/integration_scalars.rs","tooling/publication/tests/integration.rs"])
    assert.ok(!common.includes(target),"compiler/codegen/common does not reach "+target);
  // The declared Cargo inventory also observes conventional target kinds.
  // A change with unknown mode can alter the frontend's workspace discovery.
  assert.ok(policy.owingByReach([{path:commonPath}],"tests",undefined,frontend)
    .includes("runtimeKind read by compiler/frontend-ts/tests/frontend_stamp.rs"));
  // #1243 keeps both declared compiler-root digest watches, including for a
  // harness case. Only the case itself selects the memory harness directly.
  const digests=[...reach.ofPackage("tooling/cli"),...reach.ofPackage("tooling/bench")];
  assert.deepEqual(targets("compiler/core/tests/memory_analysis.rs"),
    [...new Set(["compiler/core/tests/integration_memory.rs",...digests])].sort());
  // The workspace's manifest, lock and toolchain owe every target, by name.
  const lock=owed([{path:"Cargo.lock",added:false}]);
  assert.equal(policy.rustOwed(lock),"all");
  assert.ok(lock.some(rule=>rule.name.startsWith("every Rust test target")&&/** @type {string[]} */ (rule.paths).includes("Cargo.lock")),"the fallback names the path");
});

test("a dev-dependency owes its dependent's tests and doc tests, never the dependent's rules",()=>{
  // nts-build links nts-codegen-c only as a dev-dependency.
  assert.ok(policy.testDependents("compiler/codegen/c").includes("build"));
  assert.ok(!policy.dependents("compiler/codegen/c").includes("build"),"production reach is unchanged");
  const rules=owed([{path:"compiler/codegen/c/src/lib.rs",added:false}]);
  const owedRust=policy.rustOwed(rules);
  assert.ok(Array.isArray(owedRust)&&owedRust.includes("build/tests/integration.rs"),"the dev dependent's tests are owed");
  assert.ok(policy.crates().get("build")?.doctests,"nts-build has doc tests");
  assert.ok(rules.flatMap(rule=>/** @type {{doctests?:string[]}} */ (rule).doctests??[]).includes("nts-build"),"and its doc tests, which link its dev-dependencies too");
});

test("a test that runs the compiler binary is owed by the binary's whole closure, which no Cargo edge shows",async()=>{
  const {rustTargetReach}=await import("./rust-target-reach.ts");
  const differential="tooling/differential/tests/integration.rs";
  // nts-differential has no Cargo edge to the CLI or the N-API backend, but
  // its whole-program tests run the nts binary that links them.
  for(const path of ["tooling/cli/src/main.rs","compiler/codegen/napi/src/lib.rs"]){
    const owedRust=policy.rustOwed(owed([{path,added:false}]));
    assert.ok(Array.isArray(owedRust)&&owedRust.includes(differential),path+" owes the whole-program tests");
    // Counterfactual: without the binary scan the same graph misses them.
    const blind=rustTargetReach({...policy.rustTargetGraph(),binaryRuns:new Map()}).ofSource(path);
    assert.ok(blind&&!blind.has(differential),path+" reaches them only through the binary");
  }
});

test("a runtime input owes the targets whose declarations read it",()=>{
  // Pinned to the accepted installation catalog: a pending one owes every
  // target to every change, which would make this row vacuous.
  const root=fileURLToPath(new URL('../..',import.meta.url)),trust=rustSelectorTrust(root);
  assert.equal(readDependencyCatalog(trust.dependencyCatalog??null,root).state,"current","the tree's installation catalog is current (node tooling/inputs/linker.ts work)");
  const narrowed=(/** @type {string} */ path)=>{
    const targets=policy.rustOwed(owed([{path,added:false}],trust));
    assert.ok(Array.isArray(targets)&&targets.length<policy.rustTargets().all.length,path+" owes a narrowed list: "+String(targets));
    return targets;
  };
  // The differential library reads the fixtures' shared tsconfig at run time.
  assert.ok(narrowed("tsconfig.fixtures.json").includes("tooling/differential/tests/integration.rs"));
  assert.ok(narrowed("tests/programs/arith/src/main.ts").length>0,"a corpus fixture owes the targets that read it");
  // A hand-written rule names no targets, so it owes every one.
  assert.equal(policy.rustOwed(owed([{path:"runtime/node/buffer/buffer.c",added:false}],trust)),"all");
});

test("tooling beside Cargo owes the tests only through an actual reader",()=>{
  const root=fileURLToPath(new URL('../..',import.meta.url)),trust=rustSelectorTrust(root);
  assert.equal(readDependencyCatalog(trust.dependencyCatalog??null,root).state,'current');
  const ask=(/** @type {string} */ path)=>owed([{path,added:false}],trust);
  const rustChecks=['build',...policy.RUST_STEPS];
  for(const path of ['tooling/bench/build-records.ts','tooling/bench/build-records.test.ts','tooling/gate/tree-writes.ts']){
    const rules=ask(path),steps=gateSteps(rules);
    assert.ok(steps.includes('tooling'),path);
    for(const step of rustChecks)assert.ok(!steps.includes(step),`${path} owes ${step}`);
    assert.equal(policy.rustOwed(rules),null,path);
  }
  const workload='tooling/bench/workload-serialization.json';
  assert.ok(covering(policy.rustCompileInputs(),workload).has('tooling/bench'),'the bench workload test embeds this JSON');
  const workloadRules=ask(workload);
  assert.ok(workloadRules.some(rule=>rule.name==='a Rust compile input through Cargo'));
  superset(gateSteps(workloadRules),rustChecks,workload);
  const leaf='tooling/bench/layouts-native-result.ts',runner='tooling/bench/tests/integration.rs';
  const leafRules=ask(leaf);
  assert.deepEqual(policy.rustOwed(leafRules),[runner]);
  assert.ok(!gateSteps(leafRules).includes('build'),leaf);
  assert.ok(gateSteps(ask('tooling/gate/active-command.ts')).includes('tests'));
  const oracle='tooling/differential/oracle-runtime.ts';
  assert.ok(covering(policy.rustCompileInputs(),oracle).has('tooling/differential'),'the native build reads the oracle recipe');
  const vendor='third_party/tsrs/crates/tsrs_core';
  assert.ok(covering(policy.rustCompileInputs(),vendor+'/build.rs').has(vendor),'the dependency build belongs to the repository compile inventory');
  const execution='tooling/differential/oracle-execution.ts',reader='tooling/differential/src/oracle_run.rs';
  assert.ok(selectorObservations(trust).graph.rustReach.covering(execution).has(reader));
  for(const path of [oracle,execution]){
    const targets=policy.rustOwed(ask(path));
    assert.ok(Array.isArray(targets)&&targets.includes('tooling/differential/src/lib.rs'),path);
  }
});

test("Cargo's default watch survives, and computed includes resolve or refuse by name",t=>{
  const root=testScratch(t,'cargo-build-inputs'),crate='tooling/fixture',script=crate+'/build.rs';
  mkdirSync(join(root,crate),{recursive:true});
  writeFileSync(join(root,script),'fn main() { println!("cargo:rustc-env=FIXTURE=yes"); }\n');
  const watch=()=>new Map(cargoBuildInputs(root,script,crate).map(path=>[path,new Set([crate])]));
  assert.deepEqual([...covering(watch(),crate+'/data.json')],[crate]);
  writeFileSync(join(root,script),'fn main() { println!("cargo:rerun-if-changed=data.json"); }\n');
  assert.deepEqual([...covering(watch(),crate+'/data.json')],[crate]);
  assert.equal(covering(watch(),crate+'/neighbour.json').size,0);
  writeFileSync(join(root,script),'fn main() { println!("cargo:rerun-if-env-changed=NTS_SUITE_LAYOUT"); }\n');
  assert.deepEqual(cargoBuildInputs(root,script,crate),[script]);
  const source=crate+'/src/main.rs';
  assert.deepEqual(rustIncludes(source,'include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/x.ts"))',crate),
    {paths:[crate+'/x.ts'],sources:[],generated:false});
  assert.throws(()=>rustIncludes(source,'include_bytes!(fixture_path!())',crate),/unsupported include_bytes! path in tooling\/fixture\/src\/main\.rs:1/);
});

test('the Node timers include macro owes frontend Rust checks for its six literal calls',()=>{
  const crate='compiler/frontend-ts',source=crate+'/src/node_timers.rs',directory='runtime/node/timers';
  const rust=readFileSync(fileInput(new URL('../../compiler/frontend-ts/src/node_timers.rs',import.meta.url)),'utf8');
  const timerPaths=['bundled/native.ts','bundled/host.ts','bundled/activity.ts','src/timeout.ts','src/linkedlist.ts','src/priority-queue.ts']
    .map(path=>directory+'/'+path);
  assert.deepEqual(rustIncludes(source,rust,crate),{paths:timerPaths,sources:[],generated:false});
  assert.throws(()=>rustIncludes(source,rust.replace('source!("bundled/native.ts")','source!(ENTRY)'),crate),
    /unsupported source! literal argument in compiler\/frontend-ts\/src\/node_timers\.rs:\d+/);
  for(const operands of [
    'env!("CARGO_MANIFEST_DIR"), "/../../runtime/node/timers", $path',
    'env!("CARGO_MANIFEST_DIR"), "/../../runtime/node/timers/", $path, ".ts"',
    'env!("OUT_DIR"), "/timers/", $path',
    '"../../runtime/node/timers/", $path',
  ])assert.throws(()=>rustIncludes(source,`include_str!(concat!(${operands}))`,crate),
    /unsupported include_str! path in compiler\/frontend-ts\/src\/node_timers\.rs:1/);

  const inputs=policy.rustCompileInputs(),trust=rustSelectorTrust(fileURLToPath(new URL('../..',import.meta.url)));
  for(const path of timerPaths){
    assert.ok(covering(inputs,path).has(crate),path);
    const rules=owed([{path,added:false}],trust);
    assert.ok(rules.some(rule=>rule.name==='a Rust compile input through Cargo'),path);
    assert.ok(gateSteps(rules).includes('clippy'),path);
    const targets=policy.rustOwed(rules);
    assert.ok(Array.isArray(targets)&&targets.includes(crate+'/tests/integration.rs'),path);
  }
  for(const path of [directory+'/tsconfig.json',directory+'/test/delay-honoured.js']){
    assert.ok(!covering(inputs,path).has(crate),path);
    assert.ok(!covering(inputs.behavioral??inputs,path).has(crate),path);
  }
  assert.ok(!covering(inputs,directory+'-sibling/src/timeout.ts').has(crate));
});

test("Cargo default watch depends on path directives, independent of their order",()=>{
  const root=fileURLToPath(new URL('../..',import.meta.url));
  const crate='third_party/tsrs/crates/tsrs_core',entry=crate+'/build.rs';
  const recipe=readFileSync(fileInput(new URL('../../third_party/tsrs/crates/tsrs_core/build.rs',import.meta.url)),'utf8');
  const first='fn main() {\n',check='    println!("cargo:rustc-check-cfg=cfg(compressed_ptrs)");\n';
  const watch='    println!("cargo:rerun-if-changed=../../../../tooling/bench/build-records.ts");\n';
  assert.ok(recipe.includes(first+check));
  const decode=(/** @type {string} */ source)=>cargoBuildInputs(root,entry,crate,path=>
    path===entry?source:readFileSync(join(root,path),'utf8'));
  assert.ok(decode(recipe).includes(crate));
  const before=decode(recipe.replace(first,first+watch));
  const after=decode(recipe.replace(check,check+watch));
  assert.deepEqual(before,[entry,'tooling/bench/build-records.ts']);
  assert.deepEqual(after,before);
});

test("the dependency report watches every literal operand in its actual files vector",t=>{
  const root=testScratch(t,'deps-build-inputs'),crate='tooling/deps',entry=crate+'/build.rs';
  const recipe=readFileSync(fileInput(new URL('../deps/build.rs',import.meta.url)),'utf8');
  mkdirSync(join(root,crate),{recursive:true});
  const path=join(root,entry),old='root.join("../../Cargo.lock"),';
  assert.ok(recipe.includes(old));
  const additional='root.join("../bench/build-records.ts"),';
  writeFileSync(path,recipe.replace(old,old+'\n'+additional));
  assert.ok(cargoBuildInputs(root,entry,crate).includes('tooling/bench/build-records.ts'));
  for(const spelling of ['../bench','../bench/','../..','../../']){
    writeFileSync(path,recipe.replace('fn main() {','fn main() {\nprintln!("cargo:rerun-if-changed='+spelling+'");'));
    const watches=new Map(cargoBuildInputs(root,entry,crate).map(input=>[input,new Set([crate])]));
    assert.deepEqual([...covering(watches,'tooling/bench/build-records.ts')],[crate],spelling);
  }
  const directive='println!(concat!("cargo:rerun-", "if-changed=", "../bench/build-records.ts"));';
  writeFileSync(path,recipe.replace('fn main() {','fn main() {\n'+directive));
  assert.ok(cargoBuildInputs(root,entry,crate).includes('tooling/bench/build-records.ts'));
  for(const destination of ['std::io::stdout()','io::stdout().lock()']){
    const write='use std::io::Write as _;\nwriteln!('+destination+', "cargo:rerun-if-changed=../bench/build-records.ts").unwrap();';
    writeFileSync(path,recipe.replace('fn main() {','fn main() {\n'+write));
    assert.ok(cargoBuildInputs(root,entry,crate).includes('tooling/bench/build-records.ts'),destination);
  }
  writeFileSync(path,recipe.replace('fn main() {','fn main() {\nwriteln!(unknown_writer, "cargo:rerun-if-changed=../bench/build-records.ts").unwrap();'));
  assert.throws(()=>cargoBuildInputs(root,entry,crate),/unresolved Cargo output destination in tooling\/deps\/build\.rs:\d+ at unknown_writer/);
  writeFileSync(path,recipe.replace('fn main() {','fn main() {\nprintln!(directive_format!());'));
  assert.throws(()=>cargoBuildInputs(root,entry,crate),/unresolved Cargo output format in tooling\/deps\/build\.rs:\d+ at directive_format!/);
  writeFileSync(path,recipe.replace(old,old+'\nroot.join(a_computed_path()),'));
  assert.throws(()=>cargoBuildInputs(root,entry,crate),/unmodeled dependency report path operand in tooling\/deps\/build\.rs:\d+ at a_computed_path/);
});

test("differential watches and embeds its shared recipe and refuses another producer",()=>{
  const root=fileURLToPath(new URL('../..',import.meta.url)),crate='tooling/differential',entry=crate+'/build.rs',recipe=crate+'/oracle-runtime.ts';
  const builder=readFileSync(fileInput(new URL('../differential/build.rs',import.meta.url)),'utf8');
  const source=readFileSync(fileInput(new URL('../differential/oracle-runtime.ts',import.meta.url)),'utf8');
  const decode=(/** @type {string} */ build,/** @type {string} */ inputs)=>cargoBuildInputs(root,entry,crate,path=>
    path===entry?build:path===recipe?inputs:readFileSync(join(root,path),'utf8'));
  const extra='let extra = "../bench/build-records.ts"; paths.insert(extra); execution.push((String::new(), extra));';
  const anchor='let mut rust =';
  assert.ok(builder.includes('let execution =')&&builder.includes(anchor));
  assert.ok(decode(builder,source).includes(recipe));
  assert.throws(()=>decode(builder.replace('let execution =','let mut execution =').replace(anchor,extra+'\n'+anchor),source),
    /unmodeled oracle execution producer or consumer in tooling\/differential\/build\.rs:\d+ at execution/);
  assert.throws(()=>decode(builder.replace(anchor,'paths.insert("../bench/build-records.ts");\n'+anchor),source),
    /unmodeled oracle input producer in tooling\/differential\/build\.rs:\d+ at paths/);
  const declaration='const EXECUTION_INPUTS=[';
  assert.ok(source.includes(declaration));
  const added=source.replace(declaration,declaration+"\n  new URL('./compile-reader-fixture.ts',import.meta.url),");
  assert.ok(decode(builder,added).includes(crate+'/compile-reader-fixture.ts'));
});

test("the frontend-tsrs build watches the operands it reads and refuses an opaque path",()=>{
  const root=fileURLToPath(new URL('../..',import.meta.url)),crate='compiler/frontend-tsrs',entry=crate+'/build.rs';
  const recipe=readFileSync(fileInput(new URL('../../compiler/frontend-tsrs/build.rs',import.meta.url)),'utf8');
  const original='root.join("third_party/tsrs/MANIFEST")',data='tooling/bench/build-records.ts';
  assert.ok(recipe.includes(original));
  const decode=(/** @type {string} */ source)=>cargoBuildInputs(root,entry,crate,path=>
    path===entry?source:readFileSync(join(root,path),'utf8'));
  assert.ok(decode(recipe).includes('third_party/tsrs/MANIFEST'));
  const changed=decode(recipe.replace(original,`root.join("${data}")`));
  assert.ok(changed.includes(data));
  assert.ok(!changed.includes('third_party/tsrs/MANIFEST'));
  assert.throws(()=>decode(recipe.replace(original,'root.join(new_manifest_path())')),
    /unmodeled frontend-tsrs manifest path operand in compiler\/frontend-tsrs\/build\.rs:\d+ at new_manifest_path\(\)/);
});

test("CLI generator watches resolve referenced paths or name the unresolved operand",()=>{
  const root=fileURLToPath(new URL('../..',import.meta.url)),crate='tooling/cli',entry=crate+'/build.rs';
  const declaration=fileInput(new URL('../cli/src/generator_inputs.rs',import.meta.url)),path=relative(root,fileURLToPath(declaration));
  const recipe=readFileSync(declaration,'utf8'),literal='"src/bind_scratch.rs",';
  assert.ok(recipe.includes(literal));
  const withOperand=(/** @type {string} */ source)=>source.replace(literal,literal+'\n        EXTRA_GENERATOR_INPUT,');
  const decode=(/** @type {string} */ source)=>cargoBuildInputs(root,entry,crate,name=>
    name===path?source:readFileSync(join(root,name),'utf8'));
  const data='tooling/bench/build-records.ts';
  assert.ok(!decode(recipe).includes(data));
  assert.ok(decode('const EXTRA_GENERATOR_INPUT: &str = "../bench/build-records.ts";\n'+withOperand(recipe)).includes(data));
  assert.throws(()=>decode('const EXTRA_GENERATOR_INPUT: &str = concat!("../bench/", "build-records.ts");\n'+withOperand(recipe)),
    /unresolved generator operand in tooling\/cli\/src\/generator_inputs\.rs:\d+ at EXTRA_GENERATOR_INPUT/);
});

test("shared Rust module includes use each Cargo target's manifest and build context",t=>{
  const root=testScratch(t,'shared-rust-include');
  const put=(/** @type {string} */ path,/** @type {string} */ source)=>{
    const file=join(root,path);mkdirSync(join(file,'..'),{recursive:true});writeFileSync(file,source);
  };
  const targets=['bench','cli'].map(packageName=>({directory:'tooling/'+packageName,source:'tooling/'+packageName+'/tests/integration.rs'}));
  for(const {source,directory} of targets){
    put(source,'#[path = "../../../compiler/test-support/shared.rs"] mod shared;');
    put(directory+'/data.json','{}');
  }
  put('tooling/bench/build-records.ts','export {};');
  put('compiler/test-support/shared.rs',[
    'const README: &str = include_str!("../../tooling/bench/build-records.ts");',
    'const DATA: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/data.json"));',
    'include!("more.inc");',
  ].join('\n'));
  put('compiler/test-support/more.inc','const ROOT: &str = include_str!("../../docs/README.md");');
  put('docs/README.md','old');
  const {includes}=cargoCompileInventory(root,targets,[]);
  for(const {directory} of targets){
    assert.deepEqual(includes.get(directory),new Set(['tooling/bench/build-records.ts',directory+'/data.json','compiler/test-support/more.inc','docs/README.md']));
  }
  put('compiler/test-support/more.inc','include!(concat!(env!("OUT_DIR"), "/generated.rs"));');
  const builds=[{source:'tooling/bench/build.rs',directory:'tooling/bench'}];
  assert.doesNotThrow(()=>cargoCompileInventory(root,targets.slice(0,1),builds));
  assert.throws(()=>cargoCompileInventory(root,targets,builds),/more\.inc uses OUT_DIR without a Cargo build owner in tooling\/cli/);
  put('src/root.rs','const DATA: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/docs/README.md"));');
  assert.deepEqual(cargoCompileInventory(root,[{source:'src/root.rs',directory:''}],[]).includes.get(''),new Set(['docs/README.md']));
});

test("Cargo selects and costs target-only edits behind raw, plain, linked and non-.rs Rust inputs",t=>{
  const root=testScratch(t,'rust-followed-inputs'),crate='tooling/bench';
  const put=(/** @type {string} */ path,/** @type {string} */ value)=>{
    const file=join(root,path);mkdirSync(join(file,'..'),{recursive:true});writeFileSync(file,value);
  };
  put('Cargo.toml','[workspace]\nresolver="2"\nmembers=["tooling/bench"]\n');
  put(crate+'/Cargo.toml','[package]\nname="nts-bench"\nversion="0.0.0"\nedition="2021"\n');
  put(crate+'/src/lib.rs','');
  put(crate+'/tests/integration.rs',[
    '#[path = "module.md"] mod compiled;',
    'const RAW: &str = r#include_str!("../build-records.ts");',
    'const PLAIN: &str = include_str!("../plain-control.txt");',
    'include!("source-link.inc");',
  ].join('\n'));
  put(crate+'/build-records.ts','export {};');
  put(crate+'/plain-control.txt','plain control');
  put(crate+'/tests/module.md','pub fn r#mod() {}');
  put(crate+'/tests/logical.txt','logical include context');
  put('data/actual.inc','const LINKED: &str = r#include_str!("logical.txt");');
  symlinkSync('../../../data/actual.inc',join(root,crate,'tests/source-link.inc'));
  const env=fixtureEnvironment(t);
  const init=spawnSync('git',gitArguments(['init','--quiet','--initial-branch=main']),{cwd:root,env,encoding:'utf8'});
  assert.equal(init.status,0,init.stderr);
  const paths=[crate+'/build-records.ts',crate+'/plain-control.txt','data/actual.inc',crate+'/tests/logical.txt',crate+'/tests/module.md'];
  const selector=new URL('./owed.mjs',import.meta.url).href;
  const fixture=new URL('./selector-observations-fixture.ts',import.meta.url).href;
  const script=`
    import {covering,owed,rustCompileInputs,rustCompilePaths} from ${JSON.stringify(selector)};
    import {selectorFixture} from ${JSON.stringify(fixture)};
    const crate=${JSON.stringify(crate)}, paths=${JSON.stringify(paths)}, observations=selectorFixture();
    observations.rustCompileInputs=rustCompileInputs;
    observations.crates=()=>new Map([[crate,{name:'nts-bench',runtimeTargets:[{unitTests:true}],doctests:false}]]);
    observations.testDependents=directory=>[directory];
    observations.dependents=()=>[];
    const rows=paths.map(path=>{
      const change={path,added:false,sameMode:true,least:true};
      const rules=owed([change],undefined,observations);
      return {owners:[...covering(rustCompileInputs(),path)],cost:rustCompilePaths([change]),steps:rules.flatMap(rule=>rule.steps)};
    });
    process.stdout.write(JSON.stringify(rows));`;
  const ran=spawnSync(process.execPath,['--input-type=module','-e',script],{cwd:root,env,encoding:'utf8'});
  assert.equal(ran.status,0,ran.stdout+ran.stderr);
  const rows=JSON.parse(ran.stdout);
  for(const [index,path] of paths.entries()){
    assert.deepEqual(rows[index].owners,[crate],path);
    assert.deepEqual(rows[index].cost,[path],path);
    superset(rows[index].steps,['build','clippy','tests'],path);
  }
});

test("Rust compile readers survive documentation, classification and result precision",()=>{
  const crate='tooling/bench';
  const paths=['docs/README.md','tooling/census/features.json','results/example.json'];
  const observations=selectorFixture();
  observations.rustCompileInputs=()=>new Map(paths.map(path=>[path,new Set([crate])]));
  observations.crates=()=>new Map([[crate,{name:'nts-bench',runtimeTargets:[{unitTests:true}],doctests:false}]]);
  observations.dependents=directory=>[directory];
  observations.testDependents=observations.dependents;
  for(const path of paths){
    const change={path,added:false,sameMode:true,least:true};
    const rules=owed([change],undefined,observations);
    assert.ok(gateSteps(rules).includes('tests'),path);
    assert.ok(rules.some(row=>row.name==='a Rust compile input through Cargo'));
  }
  assert.ok(!gateSteps(owed([{path:'docs/unrelated.md',added:false}],undefined,observations)).includes('tests'));
});

test("rust-inputs' reach counts a test's open only for a change that owes that test's target",t=>{
  const root=testScratch(t,"coverage-targets");
  const {env}=smallSelectorRepository(t,root,fixtureEnvironment(t),{coverage:true});
  const script=`
import assert from 'node:assert/strict';
import {owingByReach} from './tooling/gate/owed.mjs';
import {decideCoverage,trackedFrom} from './tooling/gate/rust-input-coverage.ts';
const path='data/runtime-input.txt',change=[{path,added:false}];
const reader='tests/integration.rs',unrelated='src/lib.rs';
assert.ok(owingByReach(change,'tests',undefined,reader).length>0);
assert.deepEqual(owingByReach(change,'tests',undefined,unrelated),[]);
assert.ok(owingByReach(change,'tests').length>0);
const tracked=trackedFrom([path],{present:()=>true,ignored:()=>new Set()});
const result=decideCoverage(process.cwd(),[unrelated,reader].map(source=>({
  path,source,tracked:'file',kind:'endpoint',phase:'test-runtime',requirements:['metadata:stat'],reason:null,
})),tracked);
assert.deepEqual(result.missed.map(row=>row.source),[unrelated]);
assert.deepEqual(result.reached.map(row=>row.source),[reader]);
`;
  const run=spawnTest(process.execPath,['--input-type=module','-e',script],{cwd:root,env,encoding:'utf8'});
  assert.equal(run.status,0,run.stdout+run.stderr);
});

test("every nested tooling test owes its recursive collector without an unknown-path full gate",()=>{
  for(const path of ["tooling/new/deep/a.test.ts","tooling/bench/run-session.test.ts","tooling/bootstrap/typescript.test.ts","tooling/conformance/web-platform/host-tests.test.ts"]){
    const rules=owed([{path,added:true}]);
    assert.ok(!rules.some(rule=>rule.full),path);
    assert.ok(rules.some(rule=>rule.name==="a tooling test entry"&&rule.steps.includes("tooling")),path);
  }
  assert.ok(owed([{path:"tooling/gate/tooling-test-exclusions.json",added:false}]).some(rule=>rule.full&&rule.wide));
  assert.ok(owed([{path:"tooling/conformance/unplaced-tool.ts",added:true}]).some(rule=>rule.full));
});

test("discovered entries seed the derived map with their real helper imports",()=>{
  for(const path of ["tooling/census/worker-memory.ts","tooling/bench/run-session.ts","tooling/bootstrap/typescript.ts"])
    assert.ok(stepInputs().get(path)?.has("tooling"),path);
});

test("the offline Node migration inventory owes its discovered tooling tests", () => {
  for (const added of [false, true]) for (const path of ["tooling/conformance/node-work-list.ts", "tooling/conformance/node-work-list.test.ts"]) {
    const rules = owed([{path, added}]);
    assert.ok(rules.some(rule => rule.name === "the node migration work-list inventory"));
    assert.ok(!rules.some(rule => rule.full), path);
    // A test file is test code, which the timing lint reads.
    assert.deepEqual(gateSteps(rules).sort(), ["jvm-members", "old-paths", "test-host", ...(path.includes(".test.") ? ["test-timing"] : []), "tooling", "tooling-types"], path);
    for (const step of ["addons", "profile", "integrity", "bench-agree", "interop"])
      assert.ok(!gateSteps(rules).includes(step), `${path} does not execute ${step}`);
  }
  assert.ok(owed([{path:"tooling/conformance/unplaced-inventory.ts",added:true}]).some(rule => rule.full));
});

test("the offline Node transcription proof owes its discovered tooling tests", () => {
  for (const added of [false, true]) for (const path of ["tooling/conformance/node-transcription.mjs", "tooling/conformance/node-transcription.test.mjs"]) {
    const rules = owed([{path, added}]);
    assert.ok(rules.some(rule => rule.name === "the node transcription proof"));
    assert.ok(!rules.some(rule => rule.full), path);
    // A test file is test code, which the timing lint reads.
    assert.deepEqual(gateSteps(rules).sort(), ["jvm-members", "old-paths", "test-host", ...(path.includes(".test.") ? ["test-timing"] : []), "tooling", "tooling-types"], path);
  }
  assert.ok(owed([{path:"tooling/conformance/unplaced-transcription.mjs",added:true}]).some(rule => rule.full));
});

test("offline Unicode generators leave conformance obligations with their fixture outputs", () => {
  for (const added of [false, true]) {
    const generator = owed([{ path: "tooling/unicode-cases/case-mapping.ts", added }]);
    assert.ok(!generator.some(rule => rule.full), "an offline generator is not an unplaced instrument");
    assert.ok(generator.some(rule => rule.name === "the standalone Unicode fixture generators"));
    assert.ok(!["typescript-c", "typescript-llvm", "typescript-jvm"].some(step => gateSteps(generator).includes(step)), "no gate step executes the generator");
    for (const path of ["tests/typescript/unicode/case-mapping-final-sigma.ts", "results/typescript/c/cases.tsv"]) {
      const rules = owed([{ path, added }]);
      assert.ok(!rules.some(rule => rule.full), path);
      const typescript = path.startsWith("results/typescript/c/") ? ["typescript-c"] : ["typescript-c", "typescript-llvm", "typescript-jvm"];
      superset(gateSteps(rules), typescript, path);
      superset(changeOwes([{ path: "tooling/unicode-cases/case-mapping.ts", added }, { path, added }]), typescript, "the generator does not suppress its output");
    }
  }
  assert.ok(owed([{ path: "tooling/unclassified-generator.ts", added: true }]).some(rule => rule.full), "unrelated tooling keeps its unknown-reach obligation");
});

test('URL-host provenance owes offline freshness instead of executing its backend cases',()=>{
  for(const added of [false,true]){
    const rules=owed([{path:'tooling/unicode-cases/url-hosts.ts',added}]),steps=gateSteps(rules);
    assert.ok(!rules.some(rule=>rule.full));
    assert.ok(steps.includes('unicode-freshness'));
    for(const step of ['typescript-c','typescript-llvm','typescript-jvm','typescript-oracles'])assert.ok(!steps.includes(step),step);
  }
  for(const path of ['.tool-versions','tooling/inputs/pinned-inputs.json','tests/typescript/unicode/url-hosts-idna-001.ts'])
    assert.ok(gateSteps(owed([{path,added:false}])).includes('unicode-freshness'),path);
});

test('the AWFY data pin owes its benchmark reference readers',()=>{
  for(const added of [false,true]){
    const rules=owed([{path:'tooling/bootstrap/awfy.pin',added}]);
    assert.ok(!rules.some(rule=>rule.full),'the declared pin is data, not an unplaced driver');
    superset(gateSteps(rules),['benches'],'the Rust reference reader embeds the same pin');
  }
  assert.ok([...covering(stepInputs(),'tooling/bootstrap/awfy.pin')].includes('tooling'),'real acquisition/link controls read the pin');
});

test('product type-project inputs reach the existing strict checker step',()=>{
  for(const path of ['runtime/node/net/bindings.node.mjs','runtime/node/tsconfig.bindings.json','runtime/web-platform/test/wpt/harness.ts',
    'runtime/ecmascript/providers/icu/c/provider.ts','runtime/ecmascript/providers/icu/java/provider.ts','compiler/codegen/jvm/generate-members.ts']){
    assert.ok(covering(stepInputs(),path).has('tooling-types'),'the declared type-project registry reads '+path);
    assert.ok(gateSteps(owed([{path,added:false}])).includes('tooling-types'),path);
  }
});

test('standalone Android instruments owe their own manual proof',()=>{
  for(const script of ['allocation-sweep.sh','aot-minima.sh','arm-barrier.sh','barrier.sh','on-device.sh','proxy-app.sh','ref-bytes-on-device.sh']){
    const path='tooling/android/'+script,rules=owed([{path,added:false}]);
    assert.ok(!rules.some(rule=>rule.full),path);
    // The JVM member catalogue also inspects the tooling tree.
    assert.deepEqual(gateSteps(rules).sort(),['jvm-members','old-paths','test-host','tooling-types'],path);
    assert.ok(rules.some(rule=>rule.arms.some(arm=>arm.run?.includes('sh '+path))),path+' has a manual proof');
  }
  assert.ok(owed([{path:'tooling/android/unknown-instrument.sh',added:true}]).some(rule=>rule.fallback));
  assert.ok(gateSteps(owed([{path:'tooling/android/agrees-on-device.sh',added:false}])).includes('on-device'));
});

test('the oracle runtime-paths config is placed by its strict type project',()=>{
  const path='tooling/differential/runtime-paths/tsconfig.json',rules=owed([{path,added:false}]);
  assert.ok(!rules.some(rule=>rule.full),path);
  assert.ok(covering(stepInputs(),path).has('tooling-types'),path);
  const steps=gateSteps(rules);
  assert.ok(steps.includes('tooling-types'),path);
  for(const step of [...policy.RUST_STEPS,'on-device','dex'])assert.ok(!steps.includes(step),path+' does not owe '+step);
});

test('the TypeScript and test262 data pins owe their suite readers',()=>{
  for(const family of ['typescript','test262'])for(const added of [false,true]){
    const path='tooling/bootstrap/'+family+'.pin',rules=owed([{path,added}]);
    assert.ok(!rules.some(rule=>rule.full),path+' is declared data');
    superset(gateSteps(rules),['tests',...(family==='typescript'?['corpus','typescript-c','typescript-llvm','typescript-jvm']:['test262','test262-cases','test262-builtins-cases','test262-rest-cases'])],path);
    assert.ok(covering(policy.rustCompileInputs(),path).has('tooling/suite'),'Rust include_str owns '+path+' through nts-suite');
    assert.ok([...covering(stepInputs(),path)].includes('tooling'),'the real linker controls consume '+path);
  }
});

test("bundled native dependencies owe their executed ELF and algorithm guards", () => {
  for (const path of ["build/node-deps/recipes.json", "tooling/bootstrap/node.ts", "tooling/bootstrap/node_recipe.py", "runtime/node/crypto/dh.c", "tooling/conformance/c-tests.sh"]) {
    const rules = owed([{path,added:true}]);
    superset(gateSteps(rules), ["tests", "tooling", "licenses"], path);
    assert.ok(!rules.some(rule => rule.full), `${path} has an explicit dependency rule`);
  }
  assert.ok(!owed([{path:"tooling/conformance/node-deps.mjs",added:true}]).some(rule => rule.full), "shared plan has actual gate readers");
  const standalone = owed([{path:"tooling/conformance/native-link.ts",added:true}]);
  assert.ok(!standalone.some(rule => rule.full), "standalone link wrapper has a focused witness obligation");
  assert.ok(standalone.some(rule => rule.name === "standalone native conformance probes"));
});

test("a failed Cargo metadata prerequisite is named instead of losing crate reach", t => {
  const directory = testScratch(t, "owed-cargo-failure"), repo = join(directory, "repo"), tree = join(directory, "tree");
  const bin = join(directory, "bin");
  mkdirSync(bin);
  const cargo = join(bin, "cargo");
  writeFileSync(cargo, "#!/bin/sh\nprintf '%s\\n' 'metadata prerequisite control: offline input unavailable' >&2\nexit 73\n");
  chmodSync(cargo, 0o755);
  const {env} = fullSelectorRepository(t, repo, fixtureEnvironment(t));
  const prepared = spawnSync("git", gitArguments(["worktree","add","--quiet","--detach",tree,"HEAD"]), {cwd:repo,encoding:"utf8",env});
  assert.equal(prepared.status,0,prepared.stderr);
  linkTree(tree,"work",repo,{env});
  assignTestValues(env,{PATH:`${bin}:${env.PATH}`});
  const result = spawnSync(process.execPath, [fileURLToPath(new URL("./owed.mjs", import.meta.url)), "--self-test"], {
    cwd:tree, encoding:"utf8", env,
  });
  assert.notEqual(result.status, 0, result.stdout + result.stderr);
  assert.match(result.stderr, /cargo metadata --format-version 1 --offline/);
  assert.match(result.stderr, /metadata prerequisite control: offline input unavailable/);
  assert.doesNotMatch(result.stdout, /the LLVM backend's steps|the gate steps owed/);
});

test("an earlier data path cannot erase a source script's wide obligations", () => {
  const source = "tooling/conformance/integrity.ts";
  const data = "results/test262/c/language.tsv";
  const wide = stepsFor(source).filter(step => WIDE.has(step));
  assert.ok(wide.includes("integrity-runtime"));
  for (const paths of [[data, source], [source, data]]) {
    superset(stepsFor(...paths), wide, paths.join(" then "));
  }
});

test("JSON providers have explicit reach without an unmatched-path full gate", () => {
  const json = ["runtime/ecmascript/src/json/json.ts", "runtime/ecmascript/src/json/parse.ts", "runtime/ecmascript/src/json/plain.ts", "runtime/ecmascript/src/json/stringify.ts", "runtime/ecmascript/src/json/text.ts", "runtime/ecmascript/src/json/value.ts"];
  for (const path of [...json, "tooling/conformance/provider-family-paths.test.ts"]) {
    for (const added of [false, true]) {
      const rules = owed([{ path, added }]);
      assert.ok(!rules.some(rule => rule.full), `${path} should have a precise rule`);
      superset(gateSteps(rules), ["tooling", "types"], path);
      for (const step of ["interop", "test262", "test262-cases", "test262-jvm"]) {
        assert.ok(!gateSteps(rules).includes(step), `${path} does not reach ${step}`);
      }
    }
  }
  for (const path of json) {
    superset(stepsFor(path), ["examples", "llvm", "llvm-rc", "jvm", "rc", "benches"], path);
    superset(reach(path), ["definitions", "integrity-runtime", "profile", "c-compiles", "addons", "bench-agree"], path);
    assert.ok(owed([{ path, added: false }]).flatMap(rule => rule.arms).some(arm => arm.kind === "answers" && arm.run === "sh tooling/conformance/web-platform/check.sh"), path);
  }
  assert.ok(owed([{path:"runtime/ecmascript/unplaced-provider.ts",added:true}]).some(rule=>rule.full));
  assert.ok(owed([{path:"tooling/conformance/unplaced-provider-guard.ts",added:true}]).some(rule=>rule.full));
});

test("the native counter control owes tooling without an unmatched-path full gate", () => {
  const rules = owed([{ path: "tooling/gate/fixtures/counter-thread.c", added: true }]);
  assert.ok(!rules.some(rule => rule.full));
  superset(gateSteps(rules), ["tooling"], "the counter control");
  assert.ok(!gateSteps(rules).includes("interop"));
});

test("the resident worker fixture owes its kernel controls without an unplaced instrument full gate", () => {
  const rules = owed([{ path: "tooling/census/fixtures/resident-worker.ts", added: false }]);
  assert.ok(!rules.some(rule => rule.full));
  assert.ok(rules.some(rule => rule.name === "the resident worker control fixture"));
  superset(gateSteps(rules), ["tooling"], "the resident allocation control");
  for (const step of ["interop", "test262", "test262-cases", "test262-jvm", "test262-llvm"]) {
    assert.ok(!gateSteps(rules).includes(step), `the synthetic fixture does not run in ${step}`);
  }
  // Naming the one control does not narrow production workers or unknown tools.
  for (const path of ["tooling/census/worker-memory.ts", "tooling/census/worker-pool.ts"]) {
    superset(stepsFor(path), ["tooling", "test262-cases", "test262-jvm", "test262-llvm"], path);
  }
  superset(stepsFor("tooling/census/attempt262-worker.ts"), ["test262-cases", "test262-jvm", "test262-llvm"], "the production compiler worker");
  assert.ok(owed([{ path: "tooling/census/fixtures/unknown-worker.ts", added: true }]).some(rule => rule.full));
});

test("the standalone ICU driver has an explicit validation obligation", () => {
  const rules = owed([{path:"runtime/ecmascript/tools/icu.ts",added:false}]);
  assert.ok(!rules.some(r => r.full));
  superset(gateSteps(rules), ["tooling", "licenses"], "the standalone ICU validator");
  const driver = rules.find(r => r.name === "the standalone ICU validation driver");
  assert.ok(driver?.arms.some(a => a.run.includes("icu.ts --string-case")));
});

test("the tooling load experiment has exact placement and a manual full round", () => {
  for (const added of [false, true]) {
    const rules = owed([{path:"tooling/gate/tooling-load.ts",added}]);
    assert.ok(!rules.some(rule => rule.full));
    superset(gateSteps(rules), ["tooling"], "the standalone load experiment");
    const driver = rules.find(rule => rule.name === "the standalone tooling load experiment");
    assert.ok(driver?.arms.some(arm => arm.run.includes("tooling-load.ts --out") && arm.run.includes("named agent unit")));
    assert.ok(owed([{path:"tooling/gate/tooling-load-unknown.ts",added}]).some(rule => rule.full && rule.fallback));
  }
});

test("the hand-run JVM backend instruments are placed by name, and only those two", () => {
  for (const added of [false, true]) {
    for (const path of ["tooling/gate/declines.sh", "tooling/jvm/agrees-with-c.sh"]) {
      const rules = owed([{path,added}]);
      assert.ok(!rules.some(rule => rule.full), path);
      const driver = rules.find(rule => rule.name === "the standalone JVM backend instruments");
      assert.ok(driver?.arms.some(arm => arm.run.includes("sh tooling/gate/declines.sh")), path);
      assert.ok(driver?.arms.some(arm => arm.run.includes("sh tooling/jvm/agrees-with-c.sh")), path);
      superset(gateSteps(rules), ["old-paths", "test-host", "tooling-types"], path);
    }
  }
  // Control: an unlisted sibling instrument still owes the full gate.
  for (const path of ["tooling/gate/declines-unknown.sh", "tooling/jvm/unknown.sh"])
    assert.ok(owed([{path,added:true}]).some(rule => rule.full && rule.fallback), path);
});

test("tool-written result outputs owe tree checks while recorded baselines retain their readers", () => {
  const tree = new Set(["rustfmt","format","reformat","records","old-paths","primitives","config","licenses","audit","test-host","tooling-types","benchmark-identities"]);
  for (const path of ["results/benchmarks/cells.tsv","results/typed-release/cells.tsv","results/suite/test262-expressions.md","results/a-new-tool/measurements.json"]) {
    const got=stepsFor(path);
    assert.ok(got.length>0);
    for(const step of got) assert.ok(tree.has(step), `${path}: ${got.join(" ")}`);
  }
  for (const [path,expected] of [
    ["results/test262/c/language.tsv","test262-cases"],
    ["results/test262/c/builtins.tsv","test262-builtins-cases"],
    ["results/test262/c/staging.tsv","test262-rest-cases"],
    ["results/test262/jvm/language.tsv","test262-jvm"],
    ["results/test262/llvm/language.tsv","test262-llvm"],
    ["results/typescript/jvm/cases.tsv","typescript-jvm"],
  ]) assert.ok(stepsFor(path).includes(expected), path);
});

test("benchmark run data owes only format and records without narrowing producer reach", () => {
  const run = "results/benchmarks/runs/2026-10-29-b6a6c9afa-full.json";
  const table = "results/benchmarks/full.md";
  for (const path of [run, table]) {
    for (const added of [false, true]) assert.deepEqual(changeOwes([{path, added}]).sort(), ["format", "records"], path);
  }
  // Other result paths have not acquired a blanket exemption.
  for (const path of ["results/benchmarks/runs/notes.md", "results/benchmarks/runs/nested/run.json", "results/benchmarks/cells.tsv"]) {
    assert.ok(stepsFor(path).includes("audit"), path);
  }
  for (const source of ["tooling/bench/run-record.ts", "tooling/bench/run-session.ts", "tooling/bench/src/main.rs", "benchmarks/cases/awfy-towers/case.ts"]) {
    const alone = stepsFor(source);
    assert.ok(alone.some(step => !["format", "records"].includes(step)), source);
    assert.deepEqual(stepsFor(run, table, source).sort(), [...new Set(["format", "records", ...alone])].sort(), source);
  }
});

function owes(path, want, { not = [] } = {}) {
  const got = stepsFor(path);
  const reached = reach(path);
  // Owing everything would satisfy any `want`: these are claims of reach.
  assert.ok(got.length < landing().length, `${path} owes the full gate, so this case shows nothing about its reach`);
  for (const s of want) assert.ok(reached.includes(s), `${path} should owe ${s}; owes ${reached.join(" ")}`);
  for (const s of not) assert.ok(!reached.includes(s), `${path} should not owe ${s}; owes ${reached.join(" ")}`);
  return got;
}

test("native frontend and vendor changes select native validation", () => {
  for (const path of [
    "third_party/tsrs/crates/tsrs_checker/src/checker.rs",
    "third_party/tsrs/MANIFEST",
    "compiler/frontend-tsrs/src/lib.rs",
    "compiler/frontend-tsrs/vendor.ts",
  ]) {
    owes(path, ["frontend-tsrs"]);
  }
});

test("compiler notice inputs select the independent license check", () => {
  for (const path of ["licenses/packages.json", "tooling/licenses/licenses.ts", "Cargo.lock", "compiler/core/Cargo.toml", "third_party/react-compiler/LICENSE"]) {
    assert.ok(stepsFor(path).includes("licenses"), path);
  }
  assert.ok(!stepsFor("compiler/core/src/lower.rs").includes("licenses"));
});

test("native dependency and toolchain inputs select native validation", () => {
  for (const path of ["Cargo.toml", "Cargo.lock", "rust-toolchain.toml"]) {
    assert.ok(reach(path).includes("frontend-tsrs"), path);
  }
});

test("unrelated source changes do not select native frontend integrity", () => {
  for (const path of ["docs/architecture.md", "compiler/core/src/lower.rs"]) {
    assert.ok(!stepsFor(path).includes("frontend-tsrs"), path);
  }
});

test("a representation fact is checked wherever the program it describes can change", () => {
  // What `expect-ir` reads: core's preparation, the frontend's snapshot, the
  // CLI that checks it, and the sources that state the facts.
  for (const path of [
    "compiler/core/src/hir/loops.rs",
    "compiler/frontend-ts/src/cache.rs",
    "tooling/cli/src/expect_ir.rs",
    "benchmarks/cases/optional-chain/case.ts",
    "tests/programs/a-class-expression/src/main.ts",
  ]) {
    superset(stepsFor(path), ["expect-ir"], path);
  }
  // A backend emits from the prepared program; it cannot move a fact.
});

test("a compiler change runs the core and leaves the wide steps to the full run", () => {
  const got = stepsFor("compiler/core/src/hir/lower.rs");
  for (const s of ["examples", "llvm", "jvm", "rc", "llvm-rc", "memory", "test262-cases", "test262-llvm", "test262-jvm", "outcomes", "blockers", "expect-ir", "benches", "c-compiles"]) {
    assert.ok(got.includes(s), `lowering should run ${s} per landing; runs ${got.join(" ")}`);
  }
  for (const s of WIDE) assert.ok(!got.includes(s), `lowering should leave ${s} to the full run`);
  // The rule still names them: the full run is where they are owed.
  superset(reach("compiler/core/src/hir/lower.rs"), ["integrity", "dex", "bench-agree"], "lowering, with the full run");
});

test("GTK port edits owe only the GTK build and config beyond standing checks", () => {
  for (const path of [
    "tests/gjs/button/src/main.ts",
    "tests/gjs/button/nts.config.ts",
    "tests/gjs/button/main.ui",
    "tests/gjs/host/workbench.ts",
    "tests/gjs/tsconfig.configs.json",
  ]) {
    const rules = owed([{path, added: false}]).filter(rule => rule.name !== "every change");
    assert.ok(!rules.some(rule => rule.full), path);
    assert.deepEqual([...new Set(rules.flatMap(rule => rule.steps))].sort(), ["config", "gjs-c"], path);
  }
});

test("GTK builds follow the C compiler and its runtime inputs", () => {
  for (const path of [
    "compiler/core/src/hir/lower.rs",
    "compiler/codegen/c/src/lib.rs",
    "runtime/c/nts_runtime.c",
    "runtime/gtk/gettext.ts",
    "tooling/cli/src/main.rs",
  ]) {
    assert.ok(stepsFor(path).includes("gjs-c"), path);
  }
  assert.ok(!WIDE.has("gjs-c"), "the full check runs GTK builds in core");
  assert.ok(!stepsFor("tooling/chromium/args.gn").includes("gjs-c"));
});

test("native compiler and runtime changes run shipping counting and allocation checks", () => {
  for (const path of [
    "compiler/core/src/hir/own.rs",
    "compiler/core/src/hir/escape.rs",
    "compiler/core/src/hir/regions.rs",
    "compiler/core/src/hir/regions/placement.rs",
    "compiler/core/src/hir/new-analysis/pass.rs",
    "runtime/c/nts_runtime.c",
    "runtime/c/a-new-helper.c",
  ]) {
    const rules = owed([{ path, added: false }]);
    assert.ok(!rules.some((r) => r.full), `${path} must select its checks without falling back to every step`);
    superset(gateSteps(rules), ["rc", "llvm-rc", "memory"], path);
  }
});

test("backend-only changes run counting checks for the backend they change", () => {
  const c = stepsFor("compiler/codegen/c/src/emit.rs");
  superset(c, ["rc", "memory"], "the C backend");
  assert.ok(!c.includes("llvm-rc"), "C output cannot change counted LLVM output");
  const llvm = stepsFor("compiler/codegen/llvm/src/lib.rs");
  // memory/run.sh measures every case on both backends (emit-llvm
  // --count-operations), so an LLVM change owes it too.
  superset(llvm, ["llvm-rc", "memory"], "the LLVM backend");
  assert.ok(!llvm.includes("rc"), "LLVM output cannot change the C-only rc check");
});

test("every HIR pass owes the counting checks, not just files named for ownership", () => {
  // CFG/liveness, scalarization, cycle classification and callee summaries
  // also change allocation or reference placement. Cover the whole directory.
  const listed = spawnSync("git", gitArguments(["ls-files", "--", "compiler/core/src/hir"]), {env:testEnvironment(), encoding: "utf8" });
  assert.equal(listed.status, 0, listed.stderr);
  const paths = listed.stdout.trim().split("\n").filter((p) => p.endsWith(".rs"));
  assert.ok(paths.length > 0);
  for (const path of paths) superset(stepsFor(path), ["rc", "llvm-rc", "memory"], path);
});

test("documentation changes owe no counted execution or allocation checks", () => {
  for (const path of ["README.md", "docs/architecture.md", "docs/foundations/memory.md"]) {
    const got = stepsFor(path);
    for (const step of ["rc", "llvm-rc", "memory"]) assert.ok(!got.includes(step), `${path} should not owe ${step}`);
  }
});

test("a path that is a wide step's subject still owes it per landing", () => {
  superset(stepsFor("compiler/codegen/napi/src/lib.rs"), ["addons"], "the N-API backend");
  superset(stepsFor("tooling/conformance/integrity.ts"), ["integrity"], "integrity's own tool");
  superset(stepsFor("tests/memory/closure-capture/src/main.ts"), ["memory"], "a memory case");
  superset(stepsFor("runtime/node/path/index.ts"), ["integrity-runtime", "definitions"], "a runtime module");
});

test("the JVM keeps the wide steps it chose for its own paths, and the device stays in the full run", () => {
  for (const p of ["compiler/codegen/jvm/src/lib.rs", "compiler/jvm-emitter/src/lib.rs", "runtime/jvm/NtsRuntime.java"]) {
    const got = stepsFor(p);
    for (const s of ["dex", "bench-agree", "interop"]) assert.ok(got.includes(s), `${p} should run ${s} per landing; runs ${got.join(" ")}`);
    assert.ok(!got.includes("on-device"), `${p} should leave on-device to the full run`);
  }
  // A core change does not inherit them.
  assert.ok(!stepsFor("compiler/core/src/hir/lower.rs").includes("dex"));
});

test("a path no rule names owes the full gate", () => {
  assert.deepEqual([...full()].sort(), [...landing()].sort());
  assert.equal(stepsFor("Cargo.lock").length, landing().length);
});

test("a new Cargo manifest outside the workspace's crates owes the full gate; a member crate's manifest edit does not", () => {
  // The tests' scratch owner walks up from a crate reading each Cargo.toml.
  const rule = "a new Cargo manifest outside the workspace's crates";
  const added = owed([{ path: "tooling/Cargo.toml", added: true }]);
  assert.ok(added.some(row => row.name === rule && row.full), "an added tooling/Cargo.toml");
  // #1243 also requires emitted-watch parity on every Cargo.toml change.
  assert.deepEqual(new Set(gateSteps(added)), new Set([...landing(), "cargo-watch-parity"]));
  assert.ok(!owed([{ path: "tooling/Cargo.toml", added: false }]).some(row => row.name === rule), "only a new manifest changes the walk");
  const member = owed([{ path: "compiler/core/Cargo.toml", added: false }]);
  assert.ok(!member.some(row => row.name === rule), "a member crate's own manifest is the crate graph's");
  assert.ok(gateSteps(member).includes("cargo-watch-parity"));
});

test("the least-owing edit of a path keeps only its byte readers: a test's content read must survive it", () => {
  const unwatched = "tooling/gate/test-profile.ts";
  assert.ok(policy.owingByReach([{ path: unwatched }], "tests").length > 0);
  assert.deepEqual(policy.owingByReach([{ path: unwatched, sameMode: true, least: true }], "tests"), []);
  // #1243 retains Cargo's actual watches. The CLI and bench digest readers
  // see comment bytes, so their Rust targets still run.
  const path = "compiler/core/src/lib.rs", edit = { path, sameMode: true, least: true };
  const rules = owed([edit]);
  assert.ok(policy.owingByReach([edit], "tests", undefined, "tooling/bench/tests/integration.rs").includes("a Rust compile input through Cargo"));
  assert.ok(policy.owingByReach([edit], "tests", undefined, "compiler/frontend-ts/tests/integration.rs").includes("comments"));
  assert.deepEqual(policy.owingByReach([edit], "tests", undefined, "compiler/core/tests/integration_scalars.rs"), []);
  assert.ok(!gateSteps(rules).includes("rc"));
  // A fixture's comments are its assertions: no edit of it owes less.
  const fixture = "tests/programs/hello/src/main.ts";
  assert.deepEqual(policy.owingByReach([{ path: fixture, sameMode: true, least: true }], "tests"), policy.owingByReach([{ path: fixture, sameMode: true }], "tests"));
});

test("the runner owes the full gate", () => {
  for (const p of ["tooling/gate/all.sh", "tooling/gate/run.mjs", "tooling/gate/token.sh", "tooling/gate/token-pool.ts", "tooling/gate/pinned.sh", "tooling/differential/command-entry/main.ts", "tooling/differential/command-entry/tsconfig.json"]) {
    // Every step, the wide ones too: the runner runs them all.
    assert.equal(stepsFor(p).length, allSteps().length, p);
  }
});

test("an input of a corpus's tsconfig owes that corpus's steps", () => {
  // Named by three blockers fixtures' `files`, not by any rule.
  owes("runtime/chromium/dom/types/dom-idl.d.ts", ["blockers", "integrity"], { not: ["examples", "definitions"] });
  // Extended by every fixture config.
  owes("tsconfig.fixtures.json", ["examples", "blockers", "memory", "bench-agree"]);
  owes("tests/memory/closure-capture/src/main.ts", ["memory"], { not: ["examples"] });
});

test("a crate no rule names owes what the crates that use it owe", () => {
  // semantic-schema has no rule; codegen-c and codegen-llvm depend on it.
  owes("compiler/semantic-schema/src/lib.rs", ["examples", "rc", "llvm", "llvm-rc"]);
  // A crate's own rule adds to what the crates linking it owe; it never
  // stands in for them.
  owes("compiler/codegen/llvm/src/lib.rs", ["llvm", "llvm-rc", "assembles", "corpus", "bench-agree"]);
});

test("a backend the CLI selects owes the steps that select it, not everything the CLI owes", () => {
  owes("compiler/codegen/napi/src/lib.rs", ["addons", "profile", "divergence"], { not: ["interop", "examples"] });
  // The JVM and LLVM backends build interop projects and pinned outcomes
  // through the CLI, so their own rules owe those.
  owes("compiler/codegen/jvm/src/lib.rs", ["jvm", "dex", "jvm-verifies", "interop", "outcomes", "bench-agree", "on-device"]);
  owes("compiler/jvm-emitter/src/lib.rs", ["jvm", "dex", "jvm-verifies", "interop", "outcomes"]);
  owes("compiler/codegen/llvm/src/lib.rs", ["llvm", "llvm-rc", "assembles", "interop", "outcomes", "benches", "test262-llvm"]);
  // The C backend is what the CLI runs by default: it keeps the CLI's reach.
  superset(reach("compiler/codegen/c/src/lib.rs"), ["interop", "addons", "profile", "config"], "the C backend");
});

test("interop builds only the projects a range reaches, when it can say which", () => {
  const projects = (...paths) => interopOwed(owed(paths.map((path) => ({ path, added: false }))));
  const jvm = interopBuiltWith("jvm");
  assert.ok(jvm.includes("java-from-ts") && jvm.includes("android-shape") && !jvm.includes("gtk-hello"), jvm.join(" "));
  // The JVM keeps interop per landing for its own paths, narrowed to the
  // projects built with it; a core change leaves interop to the full run.
  assert.deepEqual(projects("compiler/codegen/jvm/src/lib.rs"), jvm);
  assert.deepEqual(projects("runtime/jvm/NtsRuntime.java"), jvm);
  assert.equal(projects("compiler/core/src/hir/lower.rs"), null);
  assert.deepEqual(projects("tests/interop/gtk-hello/src/main.ts"), ["gtk-hello"]);
  assert.deepEqual(projects("tests/interop/gtk-hello/src/main.ts", "tests/interop/native-fd/build.sh"), ["gtk-hello", "native-fd"]);
  // Once interop runs for a project, it builds the ones the JVM change reaches
  // too: the narrowing still decides which.
  assert.deepEqual(projects("tests/interop/gtk-hello/src/main.ts", "compiler/codegen/jvm/src/lib.rs"), [...new Set(["gtk-hello", ...jvm])].sort());
  // The runner owes every project.
  assert.equal(projects("tooling/gate/token.sh"), "all");
});

test("the record writers owe their own tests, not the full gate", () => {
  owes("tooling/records/pending.ts", ["tooling"]);
  // No gate step runs the recorder: the full check does, after landing.
  owes("tooling/records/record-pending.ts", ["tooling"], { not: ["examples", "outcomes", "typescript-c", "benches"] });
});

test("what a step runs owes that step", () => {
  owes("tooling/conformance/integrity.ts", ["integrity", "integrity-runtime"], { not: ["examples"] });
  owes("tooling/conformance/c-compiles.mjs", ["c-compiles"], { not: ["examples"] });
  owes("tooling/gate/costs.mjs", ["integrity-runtime", "assembles", "jvm-verifies", "types"]);
  // Run by llvm, llvm-rc and jvm through all.sh's backend_examples.
  owes("tooling/differential/agree.mjs", ["llvm", "llvm-rc", "jvm"]);
  owes("tooling/android/dexes.sh", ["dex"]);
  owes("tooling/gate/definitions", ["definitions"]);
  owes("results/test262/c/language.tsv", ["test262-cases"]);
  // A backend's records owe that backend's step alone.
  owes("results/test262/jvm/language.tsv", ["test262-jvm"], { not: ["test262-cases", "examples"] });
  owes("results/test262/llvm/staging.tsv", ["test262-llvm"], { not: ["test262-jvm", "test262-cases", "examples"] });
  // The TypeScript suite: a record owes its own backend's step alone; a case
  // owes every backend's.
  owes("results/typescript/jvm/cases.tsv", ["typescript-jvm"], { not: ["typescript-c", "typescript-llvm", "test262-jvm", "test262-cases", "examples"] });
  // A case is also an input of the runner every test262 step drives (its
  // default directory), so stepInputs owes those too: broad, never short.
  owes("tests/typescript/enums/numeric-members.ts", ["typescript-c", "typescript-llvm", "typescript-jvm"], { not: ["examples"] });
  owes("tests/typescript-pending/decorators/README.md", ["typescript-c", "typescript-llvm", "typescript-jvm"], { not: ["examples", "test262-cases"] });
  owes("results/compile-times.tsv", ["compile-time", "compile-time-rc"], { not: ["examples"] });
});

test("a data file a step's tool reads beside itself owes that step", () => {
  owes("tooling/conformance/integrity.known", ["integrity", "integrity-runtime"]);
  assert.ok(stepsFor("tooling/gate/times.tsv").length < landing().length);
});

test("a private timing fixture does not make committed step estimates a verdict input", () => {
  const path = "tooling/gate/times.tsv";
  const expected = [...stepsFor("tooling/chromium/args.gn")].sort();
  const inputs = stepInputs(), previous = inputs.get(path);
  // The coarse beside-file inference may claim this reader for fixture data.
  // Inject that claim directly; the complete reader declaration must win.
  inputs.set(path, new Set([...(previous ?? []), "tooling"]));
  try {
    assert.ok(inputs.get(path).has("tooling"), "the alias inference is present");
    for (const added of [false, true]) assert.deepEqual([...changeOwes([{ path, added }])].sort(), expected);
    owes("tooling/conformance/integrity.known", ["integrity", "integrity-runtime"]);
  } finally {
    if (previous === undefined) inputs.delete(path); else inputs.set(path, previous);
  }
});

test("Chromium manual assets keep policy checks while matched tooling sources owe the suite", () => {
  const always = everyChangeSteps();
  assert.ok(!always.includes("clippy") && !always.includes("blockers"), `every change owes ${always.join(" ")}`);
  // verify.ts:71 invokes generate.py, and chromium.ts generate reads args.gn.
  // The settled Chromium rule assigns that manual route; no tooling step runs
  // it. Their former suite reach came only from raw config-discovery listings.
  // smoke.ts is a matched tooling Program source and keeps its suite reader.
  for (const p of [
    "tooling/chromium/bindgen/generate.py", "tooling/chromium/smoke.ts", "tooling/chromium/args.gn",
    "runtime/chromium/host/host.c", "runtime/chromium/adapter/dom_bridge.cc", "runtime/chromium/examples/todo/main.ts",
    "runtime/chromium/embedder/program/check.ts", "runtime/chromium/docs/lib-dom.md", "runtime/chromium/dom/types/dom-testing.d.ts",
  ]) {
    // The runtime is a Rust input: compiled or read by the Rust tests.
    const expected=p.startsWith('tooling/')?[...new Set([...always,'jvm-members','tooling-types',...(p.endsWith('.ts')?['tooling']:[])])].sort():[...new Set([...always,'build',...policy.RUST_STEPS])].sort();
    assert.deepEqual([...stepsFor(p)].sort(), expected, p);
  }
});

test("the node harness owes only what every change owes", () => {
  // Its paths in owed.mjs's NODE_HARNESS, which no gate step runs.
  const always = [...stepsFor("tooling/gate/times.tsv")].sort();
  for (const p of [
    "tooling/conformance/check.sh", "tooling/conformance/unclaimed-reviewed",
  ]) {
    assert.deepEqual([...stepsFor(p)].sort(), always, p);
  }
});

test("the finite Node preload planner and the harness it reads owe their tooling consumer",()=>{
  const always=stepsFor("tooling/gate/times.tsv");
  for(const path of ["tooling/conformance/node-preloads.ts","tooling/conformance/node-preloads.test.ts","tooling/conformance/run.mjs","tooling/conformance/run-one.mjs","tooling/conformance/tmpdir.mjs","tooling/conformance/common.mjs"])
    assert.deepEqual([...stepsFor(path)].sort(),[...new Set([...always,"tooling",...(path.includes(".test.")?["test-timing"]:[])])].sort(),path);
});

test("the declared host project reader places its own configuration",()=>{
  // compiled-axis-context.test.ts reads this actual host project through its
  // URL declaration. The basename-only control lives in the private fixture.
  const rules = owed([{path:'tooling/conformance/tsconfig.json',added:false}]);
  assert.equal(rules.some(rule => rule.full), false);
  assert.ok(gateSteps(rules).includes('tooling'));
});

test("the sealed harness runtime reaches the same consumers as the execution inventory",()=>{
  const steps=stepsFor('tooling/differential/oracle-node-harness.ts');
  assert.deepEqual([...steps].sort(),[...stepsFor('tooling/differential/oracle-execution.ts')].sort());
  for(const name of ['tooling','outcomes','program-oracles','typescript-oracles','tests'])assert.ok(steps.includes(name),name);
});

test("a node harness file a gate step runs still owes that step", () => {
  // `addons` runs build-floor.sh, which runs build.sh.
  owes("tooling/conformance/build.sh", ["addons"]);
});

test("an instrument outside the node harness that no step runs still owes the full gate", () => {
  // The node rule settles the harness's own paths, not tooling/conformance.
  assert.equal(stepsFor("tooling/conformance/not-the-node-harness.mjs").length, landing().length);
});

test("what a target brings owes the corpora built for it", () => {
  // tests/interop/chromium-surface reaches Chromium's DOM through
  // `target.chromium()` in its nts.config.ts; its tsconfig names neither half.
  owes("runtime/chromium/dom/types/lib-dom-bindings.d.ts", ["interop"]);
  owes("runtime/chromium/dom/abi/dom_idl.h", ["interop"], { not: ["blockers"] });
});

test("the files a target brings are read from its constructor", async () => {
  // targetFiles() reads target.ts's text; the constructors that need no
  // argument say what they bring themselves.
  const source = new URL("../config/src/target.ts", import.meta.url);
  const { target } = await import(source.href);
  const root = fileURLToPath(new URL("../..", import.meta.url));
  const files = targetFiles();
  assert.deepEqual([...files.keys()].sort(), Object.keys(target).sort());
  for (const [name, make] of Object.entries(target)) {
    let made;
    try { made = make(); } catch { continue; } // android, ios and macos take a required argument
    const brought = [...(made.surface ?? []), ...(made.native ?? [])].map((p) => relative(root, p));
    assert.deepEqual(files.get(name), brought, `target.${name}`);
  }
  assert.ok(files.get("chromium").length > 0, "target.chromium() brings no files");
  // And none is called outside a constructor, where no target would own it.
  const calls = readFileSync(source, "utf8").match(/runtimeFile\("/g).length;
  assert.equal([...files.values()].flat().length, calls);
});

test("what the bindings generator writes still owes its readers", () => {
  // The rule above settles the generator, not its output: a regenerated
  // declaration file is an input to the blockers fixtures' tsconfigs.
  owes("runtime/chromium/dom/types/lib-dom-bindings.d.ts", ["blockers", "integrity"]);
  owes("runtime/chromium/dom/types/dom-idl.d.ts", ["blockers", "integrity"]);
  // And together, the generator's change owes what its output owes.
  superset(reach("tooling/chromium/bindgen/generate.py", "runtime/chromium/dom/types/dom-idl.d.ts"), ["blockers", "integrity"], "a regeneration");
});

test("a gate test owes the tooling step, not the full gate", () => {
  // all.sh runs them as `node --test tooling/gate/*.test.mjs`: a glob, which
  // the step map expands to the files it matches.
  for (const p of ["tooling/gate/owed.test.mjs", "tooling/gate/cputime.test.mjs"]) {
    const steps = stepsFor(p);
    assert.ok(steps.includes("tooling"), `${p} owes ${steps.join(" ")}`);
    assert.ok(steps.length < landing().length, `${p} owes the full gate`);
  }
});

test("the step table owes what the runner owes: every step", () => {
  assert.equal(stepsFor("tooling/gate/step-table.mjs").length, allSteps().length);
});

test("the landing check owes its own tests, not the full gate", () => {
  owes("tooling/landing/selection.ts", ["tooling"], { not: ["examples", "outcomes", "typescript-c", "interop"] });
  owes("tooling/landing/queue.test.ts", ["tooling"], { not: ["examples", "outcomes", "typescript-c", "interop"] });
});

test("every step has one landing form, and the tree checks are the ten", () => {
  const { LANDING, landingTableProblem } = policy;
  assert.equal(landingTableProblem(LANDING, allSteps()), null);
  const { tests: _tests, ...missing } = LANDING;
  assert.match(landingTableProblem(missing, allSteps()), /defines step "tests", which LANDING does not place/);
  assert.match(landingTableProblem({ ...LANDING, retired: { form: "after" } }, allSteps()), /places "retired", which all.sh does not define/);
  assert.match(landingTableProblem({ ...LANDING, outcomes: { form: "fixtures", corpora: ["the nothing"] } }, allSteps()), /corpus "the nothing"/);
  assert.match(landingTableProblem({ ...LANDING, outcomes: { form: "fixtures" } }, allSteps()), /names no corpora/);
  assert.match(landingTableProblem({ ...LANDING, "typescript-c": { form: "sample" } }, allSteps()), /names no sample step/);
  assert.match(landingTableProblem({ ...LANDING, "typescript-c": { form: "sample", sample: "typescript-llvm" } }, allSteps()), /itself sampled/);
  assert.match(landingTableProblem({ ...LANDING, rustfmt: { form: "as-is" } }, allSteps()), /are not LANDING_TREE_CHECKS/);
  assert.match(landingTableProblem({ ...LANDING, build: { form: "bogus" } }, allSteps()), /no landing form/);
  assert.match(landingTableProblem({ ...LANDING, build: { form: "as-is", corpora: [] } }, allSteps()), /fields its form does not read/);
});

test("a fixture is in its corpus by its path, so a deleted one still is", () => {
  const { inCorpus } = policy;
  assert.ok(inCorpus("the outcomes", "tests/outcomes/gone/src/main.ts"));
  assert.ok(inCorpus("the examples", "tests/programs/new/tsconfig.json"));
  assert.ok(!inCorpus("the examples", "tests/refusals/x/src/main.ts"));
  assert.throws(() => inCorpus("the nothing", "tests/x"), /no corpus named/);
});

test("a range is the same change as the commits in it", () => {
  // e936aecf4 is one commit, so its range and the commit agree.
  const one = (argv) => changedPaths(argv).map((c) => `${c.path}:${c.added}:${c.deleted}`).sort();
  assert.deepEqual(one(["--range", "e936aecf4^..e936aecf4"]), one(["--commit", "e936aecf4"]));
  assert.throws(() => changedPaths(["--range", "e936aecf4"]), /A\.\.B/);
});

test("documentation owes its two readers, not the gate", () => {
  owes("docs/primitives.md", ["primitives", "records"], { not: ["examples", "interop"] });
});

test("the hand-written rules still decide what they name", () => {
  owes("tests/programs/strings/src/main.ts", ["examples", "llvm", "llvm-rc", "jvm", "rc"]);
  // An outcomes fixture owes the JVM verifier, not only reaches it: the
  // landing runs it on the fixture before it lands (LANDING's fixtures form).
  const outcome = owes("tests/outcomes/a-new-defect/src/main.ts", ["outcomes", "jvm-verifies"]);
  for (const step of ["outcomes", "jvm-verifies"]) assert.ok(outcome.includes(step), `an outcomes fixture should owe ${step}; owes ${outcome.join(" ")}`);
  assert.deepEqual(policy.LANDING["jvm-verifies"], { form: "fixtures", corpora: ["the outcomes"] });
  owes("runtime/c/nts_runtime.h", ["tests", "bench-agree", "format"]);
  owes("compiler/core/src/hir/lower.rs", ["test262-cases", "test262-jvm", "test262-llvm", "typescript-c", "typescript-llvm", "typescript-jvm", "jvm-verifies", "benches"]);
  // The JVM runtime owes the program step that runs it and the JVM's test262
  // rows, not only the lane's wide trio. (It owes the other test262 steps too,
  // but through their shared runner, which names the jar: `stepInputs`.)
  owes("runtime/jvm/src/nts/rt/NtsValue.java", ["jvm", "jvm-verifies", "test262-jvm"], { not: ["examples"] });
  // (Every compiler crate also reaches the CLI's crate, whose diagnostics rule
  // owes all the test262 steps; so a backend's own rule is its floor, not its
  // ceiling.)
  owes("compiler/codegen/jvm/src/ops.rs", ["jvm", "test262-jvm"]);
  // The jar too, and the class writer every JVM class goes through; the
  // lane's direct wide trio stays as it was.
  owes("runtime/jvm/nts-runtime.jar", ["jvm", "jvm-verifies", "test262-jvm", "dex", "bench-agree", "interop"]);
  owes("compiler/jvm-emitter/src/lib.rs", ["jvm", "jvm-verifies", "test262-jvm"]);
  // The CLI's manifest and the runner's shared pieces owe both backends' rows.
  owes("tooling/cli/Cargo.toml", ["test262-jvm"]);
  for (const file of ["tooling/census/attempt262.ts", "tooling/census/project.ts", "tooling/census/conformance262.ts"]) {
    owes(file, ["test262-cases", "test262-jvm"]);
  }
  // And the runner's tests are the tool step's now.
  owes("tooling/census/project.test.ts", ["tooling"]);
  owes("runtime/node/path/index.ts", ["definitions", "integrity-runtime", "addons", "compile-time"]);
});


test("every step the rules can owe exists", () => {
  const all = new Set(allSteps());
  for (const p of ["compiler/core/src/lib.rs", "runtime/node/fs/index.ts", "tsconfig.fixtures.json", "tooling/gate/costs.mjs"]) {
    for (const s of stepsFor(p)) assert.ok(all.has(s), `${p} owes ${s}, which all.sh does not define`);
  }
});

// ---------------------------------------------------------------------------
// The review of 2026-10-07: each case is a change that owed too little.
// ---------------------------------------------------------------------------

test("the N-API backend owes the addon steps", () => {
  owes("compiler/codegen/napi/src/lib.rs", ["addons", "profile", "divergence"]);
});

test("the C backend's actual runtime embed owes C validation without granting its neighbor the same reach", () => {
  const backend = stepsFor("compiler/codegen/c/src/lib.rs");
  const runtime = reach("runtime/c/nts_runtime.c");
  assert.ok(backend.includes('jvm-members'),'the audit reads compiler source bytes');
  assert.ok(!runtime.includes('jvm-members'),'the audit does not read runtime/c');
  // rust-runtime-structure follows Cargo roots and Rust module edges and checks
  // declaration identities. C asset bytes are outside that traversal.
  assert.ok(!runtime.includes('rust-runtime-structure'),'runtime/c/nts_runtime.c should not owe rust-runtime-structure');
  const semantic=backend.filter((/** @type {string} */ step)=>step!=='jvm-members'&&step!=='rust-runtime-structure');
  superset(runtime, semantic, "runtime/c/nts_runtime.c");
  // #1243 grants exact include paths. The sibling keeps the standing runtime
  // checks and the digest readers' Rust checks.
  const sibling = owed([{path:"runtime/c/a-file-nobody-includes-yet.c",added:true}]);
  superset(gateSteps(sibling), ["format", "examples", "rc", "llvm-rc", "clippy", "tests"], "a new runtime/c file");
  assert.ok(!reachOf(sibling).includes("c-compiles"));
});

test("a crate owes its own rule and its production consumers' rules", () => {
  superset(reach("compiler/semantic-schema/src/lib.rs"), stepsFor("compiler/core/src/lib.rs"), "semantic-schema");
  superset(reach("compiler/core/src/lib.rs"), stepsFor("compiler/codegen/c/src/lib.rs"), "core");
  for (const crate of ["compiler/codegen/common", "compiler/jvm-emitter"]) {
    superset(reach(`${crate}/src/lib.rs`), ["corpus", "benches", "bench-agree"], crate);
  }
  // nts-build reaches the CLI and nts-bench (the libuv a promised workload
  // runs on) in production, but the JVM only uses it in tests. That dev edge
  // must keep workspace tests without selecting suite runs; nts-bench's
  // production edge owes its benches.
  const build = stepsFor("build/src/lib.rs");
  superset(build, ["tests", "config", "benches"], "build's production and test consumers");
  assert.ok(!build.includes("corpus"), "build's dev-only JVM edge should not select corpus");
});

test("a deleted example still owes every step that compiles the examples", t => {
  const changes = [{ path: "tests/programs/an-example-that-was-removed/src/main.ts", added: false, deleted: true }];
  withPrivateProjectBase(t,options=>{
    const got = reachOf(owed(changes,options));
    superset(got, ["examples", "llvm", "llvm-rc", "jvm", "rc", "integrity", "example-refusals", "dex"], "a deleted example");
  });
});

test("a rename is both paths: a blocker moved out still owes blockers, and moved into examples is a new example", t => {
  const changes = parseNameStatus("R100\ttests/refusals/old-fixture/src/main.ts\ttests/programs/old-fixture/src/main.ts\nR100\ttests/refusals/old-fixture/tsconfig.json\ttests/programs/old-fixture/tsconfig.json\n");
  assert.deepEqual(changes.map((c) => [c.path, c.added, c.deleted]), [
    ["tests/refusals/old-fixture/src/main.ts", false, true],
    ["tests/programs/old-fixture/src/main.ts", true, false],
    ["tests/refusals/old-fixture/tsconfig.json", false, true],
    ["tests/programs/old-fixture/tsconfig.json", true, false],
  ]);
  withPrivateProjectBase(t,options=>{
    const owedRules = owed(changes,options);
    const rules = owedRules.map((r) => r.name);
    assert.ok(rules.includes("a new example"), rules.join(", "));
    superset(reachOf(owedRules), ["blockers", "integrity", "examples", "llvm", "jvm", "rc"], "a renamed blocker");
  });
});

test("the census files a tool runs or reads beside itself owe the test262 steps", () => {
  for (const file of ["tooling/census/attempt262-worker.ts", "tooling/census/harness.ts", "tooling/census/harness-done.ts"]) {
    owes(file, ["test262-cases", "test262-builtins-cases", "test262-rest-cases"]);
  }
});

test("an instrument no step is found to run owes the full gate", () => {
  assert.equal(stepsFor("tooling/conformance/an-instrument-nobody-runs.ts").length, landing().length);
});

test("integrity.ts, which blockers-check.mjs spawns, owes blockers", () => {
  owes("tooling/conformance/integrity.ts", ["integrity", "integrity-runtime", "blockers"]);
});

// ---------------------------------------------------------------------------
// Second round of the review.
// ---------------------------------------------------------------------------

test("a step that reads another's output through the runner owes what that step runs", () => {
  // integrity --runtime keeps its listings for definitions and compile-time
  // (run.mjs's NTS_DEFINITIONS_FROM, NTS_COMPILE_TIMES_FROM); profile's
  // emission goes to addons (NTS_ADDON_EMITTED).
  owes("tooling/conformance/integrity.ts", ["integrity-runtime", "definitions", "compile-time"]);
  owes("tooling/census/node-refusals.ts", ["profile", "addons", "c-compiles"]);
});

test("the C backend and every runtime module owe C validation", () => {
  for (const path of ["compiler/codegen/c/src/emit.rs", "runtime/web-platform/src/provider.ts", "runtime/node/http/src/main.ts"]) {
    owes(path, ["c-compiles"]);
  }
});

test("native code generation owes actual addon builds on every landing", () => {
  for (const path of ["compiler/codegen/c/src/emit/constants.rs", "compiler/codegen/napi/src/lib.rs", "compiler/codegen/common/src/lib.rs"]) {
    assert.ok(stepsFor(path).includes("addons"), `${path} emits or supplies addon code`);
  }
  for (const path of ["compiler/codegen/llvm/src/lib.rs", "compiler/codegen/jvm/src/lib.rs"]) {
    assert.ok(!stepsFor(path).includes("addons"), `${path} is not selected by the C addon builder`);
  }
});

test("an example's nts.config.ts owes config, new or changed, interop's too", () => {
  owes("tests/programs/strings/nts.config.ts", ["config"]);
  superset(changeOwes([{ path: "tests/programs/a-new-one/nts.config.ts", added: true }, { path: "tests/programs/a-new-one/tsconfig.json", added: true }]), ["config"], "a new example with a config");
  owes("tests/interop/gtk-async/nts.config.ts", ["config", "interop"]);
  const inputs=stepInputs();
  for(const path of ['tests/programs/never-added/nts.config.ts','tests/interop/never-added/nts.config.ts'])
    assert.ok(covering(inputs,path).has('config'),path+' is selected by its declared member name before it exists and after deletion');
  for(const path of ['tests/programs/never-added/not.config.ts','tests/programs/.hidden/nts.config.ts','tests/programs/node_modules/pkg/nts.config.ts'])
    assert.ok(!inputs.declaresMember(path),path+' is outside executable member discovery, though its population retains data-byte reach');
});

test("an unavailable Cargo metadata prerequisite grants no scope for compiled inputs or documentation", t => {
  const bin=testScratch(t,'owed-metadata-unavailable');
  writeFileSync(join(bin,'cargo'),'#!/bin/sh\nprintf \'metadata control stderr: toolchain unavailable\\n\' >&2\nexit 73\n',{mode:0o755});
  writeFileSync(join(bin,'rustup'),'#!/bin/sh\nprintf \'no overrides\\n\'\n',{mode:0o755});
  const script = `
    const { owed } = await import(${JSON.stringify(new URL("./owed.mjs", import.meta.url).href)});
    const { selectionInfrastructure } = await import(${JSON.stringify(new URL("./owed-range.ts", import.meta.url).href)});
    const paths=["compiler/core/src/lib.rs","runtime/c/nts_runtime.c","compiler/codegen/c/Cargo.toml","docs/primitives.md"];
    console.log(JSON.stringify(paths.map(path=>{
      try { return {path, rules:owed([{path,added:false}])}; }
      catch(error) { return {path,infrastructure:selectionInfrastructure(error),message:String(error)}; }
    })));`;
  const r = spawnSync(process.execPath, ["--input-type=module", "-e", script], {
    encoding: "utf8",
    env: fixtureEnvironment(t,{PATH:bin+':'+fixtureEnvironment(t).PATH}),
  });
  assert.equal(r.status, 0, r.stderr);
  const got = JSON.parse(r.stdout);
  for (const row of got) {
    assert.equal(row.infrastructure, true, JSON.stringify(row));
    assert.match(row.message, /cargo metadata --format-version 1 --offline/);
    assert.match(row.message, /metadata control stderr: toolchain unavailable/);
    assert.equal(row.rules, undefined, "no scope is granted without the dependency graph");
  }
});

test("the gate trees' inputs owe every step", () => {
  // Every gate tree is linked through them.
  for (const path of ["tooling/inputs/link.sh", "tooling/inputs/linker.ts", "tooling/inputs/linker.test.ts", "tooling/inputs/dependency-inputs.ts", "tooling/inputs/package-manager.ts"])
    assert.equal(stepsFor(path).length, allSteps().length, path);
});

test("the full check owes its own tests, not the full gate", () => {
  for (const path of ["tooling/full-check/service.ts", "tooling/full-check/count.ts", "tooling/full-check/service.test.ts"]) {
    for (const added of [false, true]) {
      const rules = owed([{ path, added }]);
      assert.ok(!rules.some(rule => rule.full), `${path} owes the full gate`);
      assert.ok(gateSteps(rules).includes("tooling"), `${path} owes tooling`);
    }
  }
  owes("tooling/full-check/culprit.ts", ["tooling"]);
});

test("the stable TypeScript sample stays core; full population enforcement is deferred", () => {
  assert.ok(!WIDE.has("ts-corpus"));
  assert.ok(!WIDE.has("corpus"));
  assert.ok(!allSteps().includes("ts-corpus"));
  assert.ok(landing().includes("corpus"));
});

test("the retired backend has no runnable or selected gate step", () => {
  for (const name of ["wasm", "test262-wasm"]) {
    assert.ok(!allSteps().includes(name), name);
    for (const path of ["compiler/core/src/hir/lower.rs", "tooling/cli/src/main.rs", "tests/programs/example/src/main.ts"]) {
      assert.ok(!stepsFor(path).includes(name), `${path}: ${name}`);
    }
  }
});

test("every compile-time subject owes the independent RC arm, while docs do not", () => {
  for (const path of ["compiler/core/src/hir/lower.rs", "runtime/node/path/index.ts", "tooling/conformance/integrity.ts",
    "results/compile-times.tsv", "results/compile-times-rc.tsv", "results/compile-counter-calibration.json", "results/compile-counter-rc-calibration.json", "tests/compile-time/literal-text-scaling/src/main.ts"]) {
    const steps = stepsFor(path);
    assert.equal(steps.includes("compile-time"), steps.includes("compile-time-rc"), path);
    // The recorder's precondition on the tables, their calibrations and the module tree is held at landing (#1388).
    if (/^(results|runtime|tests)\//.test(path)) assert.ok(steps.includes("records"), `${path} should owe the records tree check at landing`);
  }
  owes("results/compile-times-rc.tsv", ["compile-time", "compile-time-rc"], { not: ["examples"] });
  owes("tests/compile-time/scalar-replacement-scaling/tsconfig.json", ["compile-time", "compile-time-rc"], { not: ["examples"] });
  owes("docs/architecture.md", [], { not: ["compile-time", "compile-time-rc"] });
});

test('the shared publication crate has an explicit directory rule',()=>{
  const rules=owed([{path:'tooling/publication/src/lib.rs',added:true}]);
  assert.ok(rules.some(rule=>rule.name==='shared atomic publication'));
  superset(gateSteps(rules),['build','tests','config','examples'],'publication reaches its production consumers');
});

test('optional project member metadata retains structural gate selection without ancestor byte reach',t=>{
  const root=mkdtempSync(join(tmpdir(),'owed-optional-project-members-'));t.after(()=>rmSync(root,{recursive:true,force:true}));
  const put=(/** @type {string} */ path,/** @type {string} */ text)=>{mkdirSync(join(root,path,'..'),{recursive:true});writeFileSync(join(root,path),text);};
  put('Cargo.toml','[package]\nname="optional-members"\nversion="0.0.0"\nedition="2021"\n');put('src/lib.rs','');
  put('package.json','{}');put('tooling/gate/run.mjs','');put('tooling/gate/tooling-test-exclusions.json','[]');put('tooling/empty.test.ts','');
  put('tooling/gate/all.sh',`#!/bin/sh
if [ "$1" = --list ]; then printf '%s\\n' profile tooling; exit; fi
step "profile" node tooling/private/reader.ts
step "tooling" node tooling/empty.test.ts
`);
  put('tooling/gate/reader-inputs/main.ts','export const projectMembers=(url,prefix,options)=>({kind:"project-members",role:"compiled-program",url,prefix,...options});');
  put('tooling/private/reader.ts',"import {projectMembers} from '../gate/reader-inputs/main.ts';projectMembers(new URL('../../docs/projects/',import.meta.url),'','compiled-program',{optional:true});");
  put('docs/projects/ordinary.md','before');put('docs/projects/present/tsconfig.json','{"compilerOptions":{"types":[]},"files":["main.ts"]}');put('docs/projects/present/main.ts','export {};');
  const env=fixtureEnvironment(t);
  for(const args of [['init','--quiet'],['add','.'],['-c','user.name=selector control','-c','user.email=control@example.invalid','commit','-qm','committed project member choices']]){const result=spawnTest('git',gitArguments(args),{cwd:root,env,encoding:'utf8'});assert.equal(result.status,0,result.stderr);}
  const script=`import {owed,gateSteps,inputMetadataDeclarations} from ${JSON.stringify(new URL('./owed.mjs',import.meta.url).href)};
const choose=changes=>gateSteps(owed(changes));
console.log(JSON.stringify({edit:choose([{path:'docs/projects/ordinary.md',sameMode:true,before:'before',after:'after'}]),added:choose([{path:'docs/projects/new/tsconfig.json',added:true}]),replaced:choose([{path:'docs/projects/ordinary.md',deleted:true},{path:'docs/projects/ordinary.md/tsconfig.json',added:true}]),metadata:inputMetadataDeclarations()}));`;
  const result=spawnTest(process.execPath,['--input-type=module','-e',script],{cwd:root,env,encoding:'utf8'});
  assert.equal(result.status,0,result.stdout+result.stderr);const value=JSON.parse(result.stdout);
  assert.ok(!value.edit.includes('profile'),'ordinary ancestor prose does not change the ENOTDIR answer');
  for(const key of ['added','replaced'])assert.ok(value[key].includes('profile'),key+' changes the enumerated project choices');
  assert.ok(value.metadata.observations.some((/** @type {{observation:{kind:string,path:string,value:unknown}}} */ row)=>row.observation.kind==='fileExists'&&row.observation.path.endsWith('/docs/projects/ordinary.md/tsconfig.json')&&row.observation.value===false));

});

test('the affinity command is placed while an undeclared neighbour remains conservative',()=>{
  const command=owed([{path:'tooling/gate/affinity/main.ts',added:false}]);
  assert.ok(command.some(rule=>rule.name==='the gate affinity command'));assert.ok(!command.some(rule=>rule.full));
  assert.ok(owed([{path:'tooling/gate/affinity/undeclared.ts',added:true}]).some(rule=>rule.full));
});


test('memory census modules and controls owe their tooling tests and records check',()=>{
  for(const path of ['tooling/records/memory-census.ts','tooling/records/memory-census-record-family.ts','tooling/records/memory-census.test.ts']) {
    const steps=gateSteps(owed([{path,added:false}]));
    assert.ok(steps.includes('tooling'),path);assert.ok(steps.includes('records'),path);
  }
  const records=owed([{path:'results/memory-census/tree-teardown.json',added:true}]);
  assert.ok(gateSteps(records).includes('records'));assert.ok(!records.some(row=>row.full));
});
test('benchmark compile identities are a no-compile tree check over cases, imports, driver and records',()=>{
  assert.equal(policy.LANDING['benchmark-identities'].form,'tree');
  assert.ok(policy.TREE_CHECKS.includes('benchmark-identities'));
  const inputs=stepInputs();
  for(const path of ['benchmarks/cases/fib/case.ts','tooling/bench/compile-producer.ts','tooling/conformance/compile-diagnostics.ts','results/benchmarks/c/outcomes.tsv','runtime/ecmascript/src/json/text.ts','runtime/node/internal/utf8.ts'])
    assert.ok([...covering(inputs,path)].includes('benchmark-identities'),path);
  assert.ok([...covering(policy.corpusInputs(),'tsconfig.fixtures.json')].includes('the bench cases'),'the corpus config owner retains inherited options');
  const body=readFileSync(new URL('./all.sh',import.meta.url),'utf8');
  assert.match(body,/step "benchmark-identities" node tooling\/bench\/build-records\.ts --check-identities/);
});
