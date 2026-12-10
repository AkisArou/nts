// The crate-rule tree check over owned Cargo workspaces.
//
//   node --test tooling/gate/crate-rules.test.ts
import assert from 'node:assert/strict';
import {test} from 'node:test';
import {mkdirSync,writeFileSync} from 'node:fs';
import {join,resolve} from 'node:path';
import {fileURLToPath} from 'node:url';
import {CHECKED_ROOT,checkCrateRules} from './crate-rules.ts';
import {rulesFor} from './owed.mjs';
import {ToolingInstrumentError} from './step-result.ts';
import {testScratch} from './test-scratch.ts';
import {fixtureEnvironment} from './test-environment.ts';
import {spawnTest} from './test-wait.ts';
import {gitArguments} from './git-arguments/main.ts';

type Fixture=Parameters<typeof testScratch>[0];

/** A workspace of two members: tooling/bench, which the bench driver's rule
 * names, and tooling/fixture-crate, which no rule names. */
function workspace(t:Fixture,name:string,manifest='[workspace]\nresolver="2"\nmembers=["tooling/bench","tooling/fixture-crate"]\n'):string{
  const root=testScratch(t,name),env=fixtureEnvironment(t);
  const put=(path:string,text:string)=>{mkdirSync(join(root,path,'..'),{recursive:true});writeFileSync(join(root,path),text);};
  put('Cargo.toml',manifest);
  for(const [directory,crate] of [['tooling/bench','nts-bench'],['tooling/fixture-crate','nts-fixture-crate']] as const){
    put(directory+'/Cargo.toml',`[package]\nname="${crate}"\nversion="0.0.0"\nedition="2021"\n`);put(directory+'/src/lib.rs','');
  }
  for(const args of [['init','-q'],['add','.']]){
    const result=spawnTest('git',gitArguments(args),{cwd:root,env,encoding:'utf8'});assert.equal(result.status,0,result.stderr);
  }
  return root;
}

test('an added member no rule names is refused by name, and passes once a rule names it',t=>{
  const root=workspace(t,'crate-rules-member');
  const refused=checkCrateRules(root);
  assert.equal(refused.root,root,'the check judges the fixture workspace it was given');
  assert.equal(refused.crates,2);
  assert.equal(refused.problems.length,1,refused.problems.join('\n'));
  assert.match(refused.problems[0]!,/^nts-fixture-crate \(tooling\/fixture-crate\): no rule in tooling\/gate\/owed\.mjs owes a step for tooling\/fixture-crate\/src\/lib\.rs/);
  assert.match(refused.problems[0]!,/add a RULES entry matching tooling\/fixture-crate\//);
  // Control: the ruled member is never named, and the same workspace passes
  // with one rule for the added member beside the real rules.
  assert.ok(!refused.problems.some(problem=>problem.includes('nts-bench ')));
  const rule={name:'the fixture crate',steps:['tests']};
  const ruled=checkCrateRules(root,(path,added)=>[...rulesFor(path,added),...(path.startsWith('tooling/fixture-crate/')?[rule]:[])]);
  assert.deepEqual(ruled,{root,crates:2,problems:[]});
  // A rule that owes nothing gives the crate no reach: the selector still
  // owes the full gate through it, so it is no rule here either.
  const empty=checkCrateRules(root,(path,added)=>[...rulesFor(path,added),...(path.startsWith('tooling/fixture-crate/')?[{steps:[]}]:[])]);
  assert.equal(empty.problems.length,1);
});

test('a Cargo graph that cannot be listed, or lists nothing, is an instrument failure and never a pass',t=>{
  const root=workspace(t,'crate-rules-unlisted','[workspace\nmembers=');
  assert.throws(()=>checkCrateRules(root),error=>error instanceof ToolingInstrumentError&&error.kind==='tooling-setup'
    &&error.message.includes(`cannot list the Cargo crate graph of ${root}`)&&/cargo metadata/.test(error.message));
  const listed=workspace(t,'crate-rules-empty');
  assert.throws(()=>checkCrateRules(listed,rulesFor,()=>new Map()),error=>error instanceof ToolingInstrumentError&&error.kind==='tooling-setup'
    &&error.message===`crate-rules: the Cargo crate graph of ${listed} lists no crate`);
  const typed=new ToolingInstrumentError('tooling-setup','supplied inventory instrument');
  assert.throws(()=>checkCrateRules(listed,rulesFor,()=>{throw typed;}),error=>error===typed,'a typed instrument cause is kept as it is');
});

test('the command judges the tree it lives in, wherever it is run from',t=>{
  assert.equal(CHECKED_ROOT,resolve(fileURLToPath(new URL('../..',import.meta.url))));
  const elsewhere=workspace(t,'crate-rules-cwd'),env=fixtureEnvironment(t);
  const result=spawnTest(process.execPath,[fileURLToPath(new URL('./crate-rules.ts',import.meta.url))],{cwd:elsewhere,env,encoding:'utf8'});
  assert.equal(result.status,0,result.stdout+result.stderr);
  assert.equal(result.stdout,`crate-rules: every one of ${checkCrateRules(CHECKED_ROOT).crates} crates in ${CHECKED_ROOT} has a rule\n`);
});
