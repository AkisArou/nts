import assert from 'node:assert/strict';
import {test} from 'node:test';
import {mkdirSync,readFileSync,writeFileSync} from 'node:fs';
import {dirname,join} from 'node:path';
import {testScratch} from './test-scratch.ts';
import {fixtureEnvironment} from './test-environment.ts';
import {spawnTest} from './test-wait.ts';
import {gitArguments} from './git-arguments/main.ts';
import {oracleWorkspaceEnvironment,privateDependencyCache} from '../differential/oracle-workspace-fixture.ts';
import {installationCatalog,dependencyHash} from '../inputs/dependency-catalog.ts';
import {durableRecord} from './durable-record.ts';

test('a Rust declaration owes the tests through its imports, without a selector record or the committed-source view',t=>{
  const root=testScratch(t,'rust-declaration-reach'),env=fixtureEnvironment(t);
  const put=(path:string,body:string)=>{mkdirSync(dirname(join(root,path)),{recursive:true});writeFileSync(join(root,path),body);};
  put('Cargo.toml','[package]\nname="declaration-reach"\nversion="0.0.0"\nedition="2021"\n');
  put('src/lib.rs','');put('package.json','{"type":"module"}');
  put('shared.mjs',"export const input=new URL('./declared.txt',import.meta.url);\n");
  put('declared.txt','original');put('other.txt','original');
  put('tooling/reader.test.ts',"export const own=new URL('../other.txt',import.meta.url);\n");
  put('tooling/gate/all.sh','#!/bin/sh\nif [ "$1" = --list ]; then printf "%s\\n" tests doctests tooling; exit; fi\nstep "tests" true\nstep "doctests" true\nstep "tooling" node tooling/reader.test.ts\n');
  put('tooling/gate/run.mjs','');put('tooling/gate/tooling-test-exclusions.json','[]');
  put('tooling/gate/rust-runtime-inputs.json',JSON.stringify({version:1,targets:[{target:{source:'src/lib.rs',name:'declaration_reach',kind:['lib']},declarations:{imports:['../shared.mjs'],assets:[]}}]}));
  for(const args of [['init','-q','-b','main'],['add','.'],['commit','-qm','declared readers']]){
    const result=spawnTest('git',gitArguments(args),{cwd:root,env,encoding:'utf8'});assert.equal(result.status,0,result.stderr);
  }
  const identity={version:2 as const,pnpm:'supplied',manager:'supplied',node:process.versions.node,platform:process.platform,arch:process.arch,inputs:[],importers:[]};
  const catalog=join(testScratch(t,'declaration-reach-catalog'),'catalog.json');
  durableRecord(catalog,installationCatalog(root,{...identity,key:dependencyHash(JSON.stringify(identity))},[]));
  const dependencyCatalog={catalogPath:catalog,catalogSha256:dependencyHash(readFileSync(catalog))};
  const url=new URL('./owed.mjs',import.meta.url).href;
  const code=`import {owed} from ${JSON.stringify(url)};
const trust=${JSON.stringify({acceptedRustRecordBlob:null,dependencyCatalog})};
// Compare reader obligations independently of the policy's unconditional checks.
const choose=path=>[...new Set(owed([{path,before:'original',after:'changed',sameMode:true}],trust).filter(row=>row.name!=='every change').flatMap(row=>row.steps))];
console.log(JSON.stringify({declared:choose('declared.txt'),module:choose('shared.mjs'),other:choose('other.txt')}));`;
  const selected=spawnTest(process.execPath,['--input-type=module','-e',code],{cwd:root,env,encoding:'utf8'});
  assert.equal(selected.status,0,selected.stdout+selected.stderr);
  assert.ok(!/Rust selector/.test(selected.stderr),'no selector record is consulted: '+selected.stderr);
  const result=JSON.parse(selected.stdout) as {declared:string[];module:string[];other:string[]};
  assert.ok(result.declared.includes('tests'),'the declaration\'s asset reaches the tests: '+JSON.stringify(result));
  assert.ok(result.module.includes('tests'),'the declared import reaches the tests');
  assert.ok(!result.other.includes('tests'),'a path only a JS test reads owes no Rust test');
  assert.ok(result.other.includes('tooling'),'the JS reader keeps its own reach');
  assert.ok(!result.declared.includes('doctests'),'runtime reads owe the unit tests, not doc tests');
});

test('final owed composition retains declared exact and conservative bytes through precision and handover',t=>{
  const root=testScratch(t,'rust-selector-owed'),env=fixtureEnvironment(t);
  const put=(path:string,text:string)=>{mkdirSync(dirname(join(root,path)),{recursive:true});writeFileSync(join(root,path),text);};
  put('Cargo.toml','[package]\nname="selector-bytes"\nversion="0.0.0"\nedition="2021"\n');put('src/lib.rs','');
  put('pnpm-lock.yaml','supplied lock input\n');
  put('tooling/gate/all.sh',`#!/bin/sh
if [ "$1" = --list ]; then printf '%s\\n' tests doctests addons tooling; exit; fi
step "tests" true
step "doctests" true
step "addons" true
step "tooling" node tooling/empty.test.ts
`);
  put('tooling/gate/run.mjs','if (step.name === "addons" && plan.includes("tests")) e.NTS_ADDON_EMITTED = "output";');
  put('tooling/empty.test.ts','');put('tooling/gate/tooling-test-exclusions.json','[]');
  put('docs/bytes.ts','// old\nconstant\n');put('docs/unread.md','old prose');
  put('docs/broad/input.md','conservative prose');put('tooling/unowned/input.ts','export const unused=1;');
  const target={source:'src/lib.rs',name:'selector_bytes',kind:['lib']};
  put('tooling/gate/rust-runtime-inputs.json',JSON.stringify({version:1,targets:[{target,declarations:{imports:[],assets:[{kind:'file',path:'../docs/bytes.ts'},{kind:'conservative',path:'../docs/broad/'},{kind:'conservative',path:'../tooling/unowned/'}]}}]}));
  for(const args of [['init','-q','-b','main'],['add','.'],['-c','user.name=selector control','-c','user.email=control@example.invalid','commit','-qm','declared roles']]){const result=spawnTest('git',gitArguments(args),{cwd:root,env,encoding:'utf8'});assert.equal(result.status,0,result.stderr);}
  const dependencyEnv=oracleWorkspaceEnvironment(t,privateDependencyCache(t,root),env);
  const url=(file:string)=>JSON.stringify(new URL(file,import.meta.url).href);
  const select=(catalog:string)=>`import {owed,gateSteps,inputDirectoryDeclarations,owingByReach} from ${url('./owed.mjs')};
import {installationCatalogTrust} from ${url('../inputs/dependency-inputs.ts')};
const trust={acceptedRustRecordBlob:null,dependencyCatalog:${catalog}};
const choose=path=>gateSteps(owed([{path,before:'// old\\nconstant\\n',after:'// new\\nconstant\\n',sameMode:true}],trust));
console.log(JSON.stringify({file:choose('docs/bytes.ts'),unread:choose('docs/unread.md'),
conservative:choose('docs/broad/input.md'),added:gateSteps(owed([{path:'docs/broad/new.md',added:true}],trust)),deleted:gateSteps(owed([{path:'docs/broad/input.md',deleted:true}],trust)),
unplaced:owed([{path:'tooling/unowned/input.ts',sameMode:true}],trust).some(row=>row.full&&row.fallback),directories:inputDirectoryDeclarations(trust),
reach:{bytes:owingByReach([{path:'docs/bytes.ts',added:false}],'tests',trust),unread:owingByReach([{path:'docs/unread.md',added:false}],'tests',trust),
  leastBytes:owingByReach([{path:'docs/bytes.ts',sameMode:true,least:true}],'tests',trust)}}));`;
  // A missing installation catalog no longer owes every Rust target: what a
  // change owes the tests is what the declarations reach, either way.
  for(const catalog of ['installationCatalogTrust(process.cwd(),process.cwd())','null']){
    const selected=spawnTest(process.execPath,['--input-type=module','-e',select(catalog)],{cwd:root,env:dependencyEnv,encoding:'utf8'});assert.equal(selected.status,0,selected.stdout+selected.stderr);
    const result=JSON.parse(selected.stdout) as {reach:{bytes:string[];unread:string[];leastBytes:string[]};file:string[];unread:string[];conservative:string[];added:string[];deleted:string[];unplaced:boolean;directories:{kind:string;directory:string;steps:string[];context?:{entry:string}}[]};
    for(const step of ['tests','addons'])assert.ok(result.file.includes(step),'declared bytes retain '+step+' '+catalog);
    for(const step of ['tests','doctests','addons'])assert.ok(!result.unread.includes(step),'unread prose keeps precision: '+step+' '+catalog);
    assert.ok(result.reach.bytes.length>0,'a declared byte input reaches the tests without the every-change policy');
    assert.deepEqual(result.reach.unread,[],'unread prose reaches no test');
    // A content read must survive the least-owing edit of the bytes.
    assert.ok(result.reach.leastBytes.length>0,'declared bytes survive the least-owing edit');
    for(const name of ['conservative','added','deleted'] as const)for(const step of ['tests','addons'])assert.ok(result[name].includes(step),name+' retains '+step);
    assert.equal(result.unplaced,true,'conservative bytes do not supply executable placement');
    assert.ok(result.directories.some(row=>row.kind==='conservative'&&row.directory==='docs/broad'&&row.context?.entry==='<entry>'&&row.steps.includes('addons')));
  }
});
