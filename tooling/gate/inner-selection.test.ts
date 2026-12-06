// The inner loop's view of a tree's work: one commit holding the committed
// and the uncommitted work alike, made without touching the tree's index or
// refs, so the landing's selection reads uncommitted work as it will read it
// once committed; and the parity of the two entry points that read a range's
// rules, the landing's ruleSelect and the inner loop's innerSelection.
//
//   node --test tooling/gate/inner-selection.test.ts
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {mkdirSync,rmSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {innerSelection,snapshotWork} from './inner-selection.ts';
import {rustTargetsValue} from './rust-target-reach.ts';
import type {RangeSelection} from './owed-range.ts';
import type {Checks} from './checks.ts';
import {STEPS} from './step-table.mjs';
import {ruleSelect} from '../landing/rules.ts';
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

const OWED=['compiler/sample-alpha/src/lib.rs','tooling/sample-beta/tests/integration.rs'];
const CATALOGUE=(STEPS as readonly {name:string}[]).map(step=>step.name);
/** The range's rule evaluation as both entry points ask it, answering `checks`. */
function answering(checks:Checks,asked:string[]){
  return (_root:string,range:string):RangeSelection=>{
    asked.push(range);
    const [base,tip]=range.split('..') as [string,string];
    const view=(revision:string)=>({revision,checks,catalogue:CATALOGUE,rules:[]});
    return {base,tip,checks,views:[view(base),view(tip)],acceptedRustRecord:null};
  };
}

for(const {kind,checks,landing,inner} of [
  {kind:'a narrowed tests step',checks:{steps:['tests','clippy'],interop:null,rust:OWED.join('\n')},landing:OWED.join('\n'),inner:OWED},
  {kind:'the whole tests step',checks:{steps:['tests'],interop:null,rust:null},landing:undefined,inner:'all' as const},
  {kind:'no tests step',checks:{steps:['clippy'],interop:null,rust:null},landing:null,inner:null},
] satisfies {kind:string;checks:Checks;landing:string|undefined|null;inner:string[]|'all'|null}[]){
  test(`the landing's ruleSelect and the inner loop's innerSelection send the tests step the same targets for ${kind}`,t=>{
    const {tree,env,git}=repository(t);
    writeFileSync(join(tree,'sample-crate/src/added.rs'),'pub fn added() {}\n');
    const asked:string[]=[];
    const ours=innerSelection(tree,'main',env,answering(checks,asked));
    const selected=ruleSelect(tree,join(tree,'no-costs.json'),{slots:24,frontends:4,seconds:600},undefined,answering(checks,asked))(ours.base,ours.tip,['sample-crate/src/added.rs']);
    assert.deepEqual(asked,[ours.base+'..'+ours.tip,ours.base+'..'+ours.tip],'both read one range: the merge base to the work');
    assert.equal(ours.base,git('rev-parse','main'));
    // What the landing's run gives the tests step (run.ts): the tests row when
    // owed, with NTS_RUST_TARGETS only for a narrowed selection.
    const testsRow=selected.selection.landing.some(row=>row.step==='tests');
    const sent=!testsRow?null:selected.rust?.length?selected.rust.join('\n'):undefined;
    assert.equal(sent,landing,'the landing');
    assert.deepEqual(ours.targets,inner,'the inner loop');
    assert.equal(ours.targets===null?null:rustTargetsValue(ours.targets),sent,'the same NTS_RUST_TARGETS, or the same absence of the tests step');
  });
}
