import assert from 'node:assert/strict';
import {test} from 'node:test';
import {execFileSync} from 'node:child_process';
import {existsSync,mkdirSync,mkdtempSync,realpathSync,rmSync,statSync,writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {basename,dirname,isAbsolute,join,relative,sep} from 'node:path';
import {fileURLToPath} from 'node:url';
import {gitArguments} from './git-arguments/main.ts';
import {fixtureEnvironment} from './test-environment.ts';
import {cargoRuntimeTargets} from './cargo-inputs.ts';
import {selectRange} from './owed-range.ts';
import {dependencyCache} from '../inputs/dependency-inputs.ts';
import {RUST_SELECTOR_RECORD} from './rust-selector-record.ts';
import {fullSelectorRepository} from './selector-repository-fixture.ts';

test('the complete Cargo population is selected through private range endpoints without a selector record',t=>{
  const directory=mkdtempSync(join(tmpdir(),'selector-population-')),repo=join(directory,basename(directory)+'-repo');
  t.after(()=>rmSync(directory,{recursive:true,force:true}));
  const env={...fixtureEnvironment(t),GIT_AUTHOR_NAME:'test',GIT_AUTHOR_EMAIL:'test@example.invalid',GIT_COMMITTER_NAME:'test',GIT_COMMITTER_EMAIL:'test@example.invalid'};
  const git=(...args:string[])=>execFileSync('git',gitArguments(['-c','core.hooksPath=/dev/null',...args]),{cwd:repo,env,encoding:'utf8',stdio:['ignore','pipe','pipe']}).trim();
  const installation=fullSelectorRepository(t,repo,env);
  // The private cache is owner-only and lives in the test's own directory,
  // so a test killed before its cleanup leaves nothing in the shared cache.
  assert.equal(statSync(installation.cache).mode&0o777,0o700);
  assert.equal(dependencyCache(repo,installation.env),installation.cache);
  const within=(root:string,path:string)=>{const rest=relative(realpathSync(root),path);return rest!=='..'&&!rest.startsWith('..'+sep)&&!isAbsolute(rest);};
  const source=fileURLToPath(new URL('../..',import.meta.url));
  const shared=dirname(dependencyCache(dirname(git('-C',source,'rev-parse','--path-format=absolute','--git-common-dir'))));
  assert.equal(within(shared,installation.cache),false,'the private cache is outside the shared dependency cache');
  assert.equal(within(directory,installation.cache),true,'and inside the test directory its cleanup removes');
  const actual=cargoRuntimeTargets(repo),expected=cargoRuntimeTargets(source);
  assert.deepEqual(actual,expected);assert.ok(actual.length>1,'this control must retain the actual complete population');
  assert.equal(existsSync(join(repo,RUST_SELECTOR_RECORD)),true);
  git('rm','--',RUST_SELECTOR_RECORD);git('commit','-qm','an absent selector record changes nothing');
  const base=git('rev-parse','HEAD');git('update-ref','refs/heads/main',base);
  const path='tooling/census/full-population-control.test.ts';
  mkdirSync(join(repo,'tooling/census'),{recursive:true});writeFileSync(join(repo,path),"import {test} from 'node:test';test('new full-population leaf',()=>{});\n");
  git('add',path);git('commit','-qm','new leaf through the complete source population');
  const selected=selectRange(repo,`${base}..HEAD`,installation.env);
  assert.deepEqual(selected.candidateNewPaths?.paths,[path]);assert.equal(selected.rustRecords,undefined,'no selector record is consulted');
  assert.ok(selected.checks.steps.includes('tooling'));
  assert.equal(selected.views.some(view=>view.rules.some(rule=>rule.name==='owes the full gate')),false);
  assert.deepEqual([...selected.checks.steps].sort(),['build','jvm-members','old-paths','test-host','tooling','tooling-types'],'a tooling leaf owes no Rust step');
  assert.ok(selected.checks.tooling?.split('\n').includes(path),'the new test owes itself');
  assert.ok(selected.checks.tooling!.split('\n').length<20,'and the few files whose type project reads it, never the whole suite');
});
