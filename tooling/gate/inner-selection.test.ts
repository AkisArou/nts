// The inner loop's view of a tree's work: one commit holding the committed
// and the uncommitted work alike, made without touching the tree's index or
// refs, so the landing's selection reads uncommitted work as it will read it
// once committed.
//
//   node --test tooling/gate/inner-selection.test.ts
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {mkdirSync,rmSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {innerSelection,snapshotWork} from './inner-selection.ts';
import {gitArguments} from './git-arguments/main.ts';
import {testScratch} from './test-scratch.ts';
import {fixtureEnvironment} from './test-environment.ts';

function repository(t:Parameters<typeof fixtureEnvironment>[0]){
  const root=testScratch(t,'inner-snapshot'),tree=join(root,'tree'),env=fixtureEnvironment(t,{TMPDIR:join(root,'tmp')});
  mkdirSync(join(tree,'sample-crate/src'),{recursive:true});mkdirSync(env.TMPDIR!,{recursive:true});
  const git=(...args:string[])=>{
    const ran=spawnSync('git',gitArguments(args),{cwd:tree,env,encoding:'utf8'});
    assert.equal(ran.status,0,ran.stderr);return ran.stdout.trim();
  };
  git('init','-q','-b','main');
  writeFileSync(join(tree,'.gitignore'),'target/\n');
  writeFileSync(join(tree,'sample-crate/src/lib.rs'),'pub fn kept() {}\n');
  writeFileSync(join(tree,'sample-crate/src/gone.rs'),'pub fn gone() {}\n');
  writeFileSync(join(tree,'sample-crate/src/edited.rs'),'pub fn before() {}\n');
  git('add','.');git('-c','user.name=fixture','-c','user.email=fixture@example.invalid','commit','-qm','base');
  return {tree,env,git};
}

test('a clean tree is its HEAD: no commit is made for it',t=>{
  const {tree,env,git}=repository(t);
  assert.equal(snapshotWork(tree,env),git('rev-parse','HEAD'));
});

test('uncommitted work is one commit on HEAD with new untracked, modified and deleted files, never an ignored one, and the tree is left as it was',t=>{
  const {tree,env,git}=repository(t);
  writeFileSync(join(tree,'sample-crate/src/added.rs'),'pub fn added() {}\n');
  writeFileSync(join(tree,'sample-crate/src/edited.rs'),'pub fn after() {}\n');
  rmSync(join(tree,'sample-crate/src/gone.rs'));
  mkdirSync(join(tree,'target'));writeFileSync(join(tree,'target/ignored.rs'),'');
  const status=git('status','--porcelain'),refs=git('for-each-ref'),head=git('rev-parse','HEAD');
  const work=snapshotWork(tree,env);
  assert.notEqual(work,head);
  assert.equal(git('rev-parse',work+'^'),head,'the work is a commit on HEAD');
  assert.deepEqual(git('diff','--name-status','--no-renames',head,work).split('\n').sort(),
    ['A\tsample-crate/src/added.rs','D\tsample-crate/src/gone.rs','M\tsample-crate/src/edited.rs'],
    'the untracked file in the crate is in the work; the ignored file is not');
  assert.equal(git('show',work+':sample-crate/src/edited.rs'),'pub fn after() {}');
  assert.deepEqual([git('status','--porcelain'),git('for-each-ref'),git('rev-parse','HEAD')],[status,refs,head],
    'the index, the refs and HEAD are as they were');
  assert.equal(git('diff','--cached','--name-only'),'','nothing was staged in the tree\'s own index');
});

test('staged work is in the commit too, and the same work makes the same tree',t=>{
  const {tree,env,git}=repository(t);
  writeFileSync(join(tree,'sample-crate/src/edited.rs'),'pub fn staged() {}\n');git('add','sample-crate/src/edited.rs');
  const first=snapshotWork(tree,env),second=snapshotWork(tree,env);
  assert.equal(git('rev-parse',first+'^{tree}'),git('rev-parse',second+'^{tree}'));
  assert.equal(git('show',first+':sample-crate/src/edited.rs'),'pub fn staged() {}');
});

test("work that touches a crate owes every Rust test target, and a docs change owes none",t=>{
  const {tree,env,git}=repository(t);
  mkdirSync(join(tree,'docs'));writeFileSync(join(tree,'docs/page.md'),'words\n');
  const docs=innerSelection(tree,'main',env);
  assert.equal(docs.base,git('rev-parse','main'));
  assert.equal(docs.targets,null);
  writeFileSync(join(tree,'sample-crate/src/added.rs'),'pub fn added() {}\n');
  assert.equal(innerSelection(tree,'main',env).targets,'all','an uncommitted, untracked source counts');
});
