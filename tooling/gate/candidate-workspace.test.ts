// A range that deletes or renames a crate: the selection resolves the base's
// crate- and target-scoped obligations against the candidate's own Cargo
// workspace, so the build and tests never name a package the candidate lacks.
import assert from 'node:assert/strict';
import {test} from 'node:test';
import {execFileSync,spawnSync} from 'node:child_process';
import {mkdirSync,readFileSync,rmSync,writeFileSync} from 'node:fs';
import {dirname,join} from 'node:path';
import {gitArguments} from './git-arguments/main.ts';
import {fixtureEnvironment} from './test-environment.ts';
import {testScratch} from './test-scratch.ts';
import {TEST_PROFILE_MANIFEST} from './test-profile.ts';
import {cargoOutput} from './cargo.ts';
import {selectRange,unionViews} from './owed-range.ts';
import {cargoWorkspace,reportAbsent,resolveInCandidate,type CargoWorkspace} from './candidate-workspace.ts';
import type {Checks} from './checks.ts';

const workspace=(packages:string[],targets:string[]):CargoWorkspace=>({packages:new Set(packages),targets:new Set(targets)});
const base=workspace(['a','b'],['a/src/lib.rs','b/src/lib.rs']),candidate=workspace(['a'],['a/src/lib.rs']);
const read=(endpoint:'base'|'candidate')=>endpoint==='base'?base:candidate;

test('a crate only the base has is dropped and reported; the candidate keeps the rest',()=>{
  const got=resolveInCandidate({steps:['doctests','tests','tooling'],interop:null,doctests:'a b',rust:'a/src/lib.rs\nb/src/lib.rs',tooling:'x.test.ts'},read);
  assert.deepEqual(got.absent,{doctests:['b'],rust:['b/src/lib.rs']});
  assert.deepEqual(got.checks,{steps:['doctests','tests','tooling'],interop:null,doctests:'a',rust:'a/src/lib.rs',tooling:'x.test.ts'});
  const lines:string[]=[];reportAbsent(got.absent,line=>lines.push(line));
  assert.deepEqual(lines,["not in the candidate's Cargo workspace, dropped from doctests: b; its dependants stay owed through the touched files",
    "not in the candidate's Cargo workspace, dropped from the Rust test targets: b/src/lib.rs; its dependants stay owed through the touched files"]);
});

test('an emptied scope drops its step and never widens to the whole step',()=>{
  const got=resolveInCandidate({steps:['doctests','tests'],interop:null,doctests:'b',rust:'b/src/lib.rs'},read);
  assert.deepEqual(got.checks.steps,[]);
  // The full gate keeps every step: there an emptied scope is the whole step.
  const full=resolveInCandidate({steps:'all',interop:null,doctests:'b',rust:'b/src/lib.rs'},read);
  assert.equal(full.checks.steps,'all');assert.equal(full.checks.doctests,null);assert.equal(full.checks.rust,null);
});

test('a name neither workspace has is a rule defect, never filtered',()=>{
  assert.throws(()=>resolveInCandidate({steps:['doctests'],interop:null,doctests:'a ghost'},read),
    /the rules owe doctests of crate ghost, which neither the base's nor the candidate's Cargo workspace has: a defect in owed\.mjs's output/);
  assert.throws(()=>resolveInCandidate({steps:['tests'],interop:null,rust:'ghost/src/lib.rs'},read),/Rust test target ghost\/src\/lib\.rs/);
});

test('unscoped or unowed checks read no workspace',()=>{
  const none=()=>{throw new Error('read a workspace');};
  for(const checks of [{steps:['doctests','tests'],interop:null,doctests:null,rust:null},{steps:['tooling'],interop:null,doctests:'b',rust:'b/src/lib.rs'}] as Checks[])
    assert.deepEqual(resolveInCandidate(checks,none),{checks,absent:{doctests:[],rust:[]}});
  // Every name present in the candidate: the base is never read.
  const only=resolveInCandidate({steps:['doctests'],interop:null,doctests:'a'},endpoint=>endpoint==='candidate'?candidate:none());
  assert.deepEqual(only.absent,{doctests:[],rust:[]});
});

// The rules stub owes, for a change under a crate's directory, the doctests and
// test targets its tree's rules.json lists for that directory: what owed.mjs
// owes through the crate graph, the crate and its dependants.
const RULES=`import {readFileSync} from "node:fs";
const table=JSON.parse(readFileSync(new URL("../../rules.json",import.meta.url),"utf8"));
export const owed=changes=>changes.flatMap(({path})=>Object.entries(table).filter(([dir])=>path.startsWith(dir))
  .map(([dir,row])=>({name:"crate "+dir,paths:[path],steps:["doctests","tests"],arms:[],doctests:row.doctests,rust:row.rust})));
export const gateSteps=rules=>[...new Set(rules.flatMap(r=>r.steps))];
export const allSteps=()=>["doctests","tests","tooling"];
export const rustOwed=rules=>gateSteps(rules).includes("tests")?[...new Set(rules.flatMap(r=>r.rust))].sort():null;
`;

test('a range that deletes, renames or misnames a crate selects only what the candidate can build',t=>{
  const repo=testScratch(t,'candidate-workspace'),target=join(testScratch(t,'candidate-workspace-target'),'target');
  const env={...fixtureEnvironment(t),GIT_AUTHOR_NAME:'t',GIT_AUTHOR_EMAIL:'t@t',GIT_COMMITTER_NAME:'t',GIT_COMMITTER_EMAIL:'t@t'};
  const git=(...args:string[])=>execFileSync('git',gitArguments(args),{cwd:repo,env,encoding:'utf8',stdio:['ignore','pipe','pipe']}).trim();
  const write=(path:string,text:string)=>{mkdirSync(dirname(join(repo,path)),{recursive:true});writeFileSync(join(repo,path),text);};
  const profile=readFileSync(TEST_PROFILE_MANIFEST,'utf8').split(/(?=^\[)/m).find(part=>part.startsWith('[profile.nts-dev]'))!;
  const crate=(name:string,dependency?:string)=>{
    write(`${name}/Cargo.toml`,`[package]\nname="${name}"\nversion="0.0.0"\nedition="2024"\n`+(dependency?`[dependencies]\n${dependency}={path="../${dependency}"}\n`:''));
    write(`${name}/src/lib.rs`,`/// \`\`\`\n/// assert_eq!(${name}::one(), 1);\n/// \`\`\`\npub fn one() -> u32 { ${dependency?`${dependency}::one()`:'1'} }\n#[test]\nfn unit() { assert_eq!(one(), 1); }\n`);
  };
  const members=(names:string[])=>{
    write('Cargo.toml',`[workspace]\nmembers=[${names.map(name=>`"${name}"`).join(',')}]\nresolver="2"\n`+profile);
    cargoOutput(['generate-lockfile','--offline'],{cwd:repo,env,stdio:['ignore','pipe','pipe']});
  };
  const rules=(table:Record<string,{doctests:string[];rust:string[]}>)=>write('rules.json',JSON.stringify(table));
  const owes=(...names:string[])=>({doctests:names,rust:names.map(name=>`${name}/src/lib.rs`)});
  write('tooling/gate/owed.mjs',RULES);
  crate('b');crate('a','b');crate('lone');members(['a','b','lone']);
  rules({'a/':owes('a'),'b/':owes('b','a'),'lone/':owes('lone')});
  git('init','-qb','main');git('add','.');git('commit','-qm','base');
  const start=git('rev-parse','HEAD');
  const candidate=(name:string,change:()=>void)=>{
    git('checkout','-qb',name,start);change();git('add','-A','.');git('commit','-qm',name);
    return selectRange(repo,`${start}..HEAD`);
  };
  const doctests=(crates:string,artifacts:string)=>spawnSync(process.execPath,[new URL('./build.ts',import.meta.url).pathname,'--profile','nts-dev','--no-compiler','--gate','doctests'],
    {cwd:repo,encoding:'utf8',env:{...env,CARGO_TARGET_DIR:target,CARGO_INCREMENTAL:undefined,NTS_TEST_PROFILE:undefined,
      NTS_DOCTEST_CRATES:crates,NTS_DOCTEST_PREPARATION:join(repo,artifacts),NTS_BUILD_DOCTESTS:'1',NTS_GATE_RUN_DIR:repo}});

  // Deleting b: its dependant a stays owed through a's own edit.
  const deleted=candidate('delete',()=>{rmSync(join(repo,'b'),{recursive:true});crate('a');members(['a','lone']);rules({'a/':owes('a'),'lone/':owes('lone')});});
  assert.deepEqual(deleted.absent,{doctests:['b'],rust:['b/src/lib.rs']});
  assert.deepEqual(deleted.checks.steps,['doctests','tests']);
  assert.equal(deleted.checks.doctests,'a');assert.equal(deleted.checks.rust,'a/src/lib.rs');
  const built=doctests(deleted.checks.doctests!,'selected.json');
  assert.equal(built.status,0,built.stdout+built.stderr);
  const replayable=cargoWorkspace(repo,env).targets;
  assert.ok(deleted.checks.rust!.split('\n').every(source=>replayable.has(source)),'every selected target has a test binary to replay');
  // Counterfactual: the endpoints' plain union hands Cargo the deleted package.
  const union=unionViews(deleted.views).doctests!;
  assert.deepEqual(union.split(' ').sort(),['a','b']);
  const refused=doctests(union,'union.json');
  assert.equal(refused.status,101,refused.stdout+refused.stderr);
  assert.match(refused.stderr,/package ID specification `b` did not match any packages/);

  // Renaming b to c: the new name is owed through its files, the old one is absent.
  const renamed=candidate('rename',()=>{rmSync(join(repo,'b'),{recursive:true});crate('c');crate('a','c');members(['a','c','lone']);rules({'a/':owes('a'),'c/':owes('c','a'),'lone/':owes('lone')});});
  assert.deepEqual(renamed.absent,{doctests:['b'],rust:['b/src/lib.rs']});
  assert.deepEqual(renamed.checks.doctests!.split(' ').sort(),['a','c']);
  assert.deepEqual(renamed.checks.rust!.split('\n'),['a/src/lib.rs','c/src/lib.rs']);

  // Deleting a crate nothing depends on leaves neither step owed, not the whole of each.
  const lone=candidate('lone',()=>{rmSync(join(repo,'lone'),{recursive:true});members(['a','b']);rules({'a/':owes('a'),'b/':owes('b','a')});});
  assert.deepEqual(lone.absent,{doctests:['lone'],rust:['lone/src/lib.rs']});
  assert.deepEqual(lone.checks.steps,[]);

  // A rule naming a crate neither workspace has is refused by name.
  assert.throws(()=>candidate('misnamed',()=>{write('a/src/extra.rs','\n');rules({'a/':owes('a','ghost'),'b/':owes('b','a'),'lone/':owes('lone')});}),
    /the rules owe doctests of crate ghost, which neither the base's nor the candidate's Cargo workspace has/);
});
