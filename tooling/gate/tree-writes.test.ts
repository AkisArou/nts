// The tree-write audit: a step that writes inside the checked tree fails by
// name; one that writes only its own outputs passes; a write no single step is
// proved to have made reds the run without blaming one.
import assert from 'node:assert/strict';
import {test} from 'node:test';
import {mkdirSync,readFileSync,symlinkSync,writeFileSync,chmodSync} from 'node:fs';
import {join} from 'node:path';
import {TreeWriteAudit,diffListings,listTree,sanctionedOutputs,type TreeListing} from './tree-writes.ts';
import {gateEnvironment} from './canonical-environment.ts';
import {gateFixtureMemory,writeGateFixtureScript} from './fixed-members-fixture.ts';
import {copyModuleClosure} from './module-closure-fixture.ts';
import {scratchRepo} from '../landing/scratch-repo.ts';
import {spawnTest} from './test-wait.ts';
import {fixtureEnvironment} from './test-environment.ts';
import {testScratch} from './test-scratch.ts';
import {generatedJavaScript} from './generated-javascript.ts';

const entry=(mtimeMs:number,kind:'file'|'directory'='file')=>({kind,size:1,mtimeNs:BigInt(mtimeMs)*1_000_000n,ino:1n});

/** An audit over listings the test supplies, on a clock the test turns. */
function audited(){
  let now=1_000,listing:TreeListing=new Map([['.',entry(0,'directory')]]);
  const audit=new TreeWriteAudit('/tree',{excluded:[],clock:()=>now,list:()=>new Map(listing)});
  return {audit,at:(ms:number)=>{now=ms;},write:(path:string,mtimeMs:number)=>{listing.set(path,entry(mtimeMs));}};
}

test('a write inside exactly one step window, after the last listing, is that step\'s alone',()=>{
  const {audit,at,write}=audited();
  audit.begin();
  at(2_000);audit.started('a');
  at(3_000);audit.started('b');
  at(4_000);audit.ended('b');audit.scan();
  at(5_000);write('.nts/x',4_500);audit.ended('a');audit.scan();
  assert.deepEqual(audit.takeSole('a').map(w=>w.path),['.nts/x']);
  assert.deepEqual(audit.takeSole('b'),[]);
  assert.equal(audit.clean,true);
});

test('overlapping windows name every candidate and blame none',()=>{
  const {audit,at,write}=audited();
  audit.begin();
  at(2_000);audit.started('a');
  at(3_000);audit.started('b');
  at(4_000);write('.nts/x',3_500);audit.ended('b');audit.scan();
  assert.deepEqual(audit.takeSole('a'),[]);assert.deepEqual(audit.takeSole('b'),[]);
  assert.deepEqual(audit.shared.map(w=>[w.path,w.candidates]),[['.nts/x',['a','b']]]);
  assert.equal(audit.clean,false);
});

test('a preserved old mtime is never pinned on the one step that ran',()=>{
  const {audit,at,write}=audited();
  audit.begin();
  at(2_000);audit.started('a');
  at(3_000);write('copied',5);audit.ended('a');audit.scan();
  assert.deepEqual(audit.takeSole('a'),[]);
  assert.deepEqual(audit.shared.map(w=>[w.path,w.candidates]),[['copied',['a']]]);
});

test('a time later than the listing that found it is not proof either',()=>{
  const {audit,at,write}=audited();
  audit.begin();
  at(2_000);audit.started('a');
  at(3_000);write('touched',9_000);audit.ended('a');audit.scan();
  assert.deepEqual(audit.takeSole('a'),[]);
  assert.equal(audit.shared.length,1);
});

test('a removal is dated by its parent, and a directory\'s membership is a change of its own',()=>{
  const before:TreeListing=new Map([['.',entry(0,'directory')],['d',entry(0,'directory')],['d/f',entry(0)]]);
  const after:TreeListing=new Map([['.',entry(0,'directory')],['d',entry(7,'directory')]]);
  assert.deepEqual(diffListings(before,after).map(c=>[c.change,c.path,c.atMs]),[['removed','d/f',7],['modified','d',7]]);
});

test('the walk excludes the sanctioned outputs, records links without following them, and names an unreadable entry',t=>{
  const root=testScratch(t,'tree-walk');
  mkdirSync(join(root,'target/debug'),{recursive:true});writeFileSync(join(root,'target/debug/x'),'');
  mkdirSync(join(root,'src'));writeFileSync(join(root,'src/a.ts'),'');
  const outside=testScratch(t,'tree-walk-outside');writeFileSync(join(outside,'big'),'');
  symlinkSync(outside,join(root,'third_party'));
  const listing=listTree(root,sanctionedOutputs(root,join(root,'target')));
  assert.deepEqual([...listing.keys()].sort(),['.','src','src/a.ts','third_party']);
  assert.equal(listing.get('third_party')?.link,outside);
  mkdirSync(join(root,'locked'));chmodSync(join(root,'locked'),0o000);
  try { assert.throws(()=>listTree(root,['target']),/the tree audit cannot read locked/); }
  finally { chmodSync(join(root,'locked'),0o755); }
});

/** One gate run in its own unit, over a fixture all.sh whose one step does `body`. */
function gateRun(t:import('node:test').TestContext,name:string,body:string){
  const {dir:run,root}=scratchRepo(t,name),gate=join(root,'tooling/gate');
  const memory=gateFixtureMemory(join(run,'memory'),root);
  mkdirSync(gate,{recursive:true});
  copyModuleClosure(['tooling/gate/run.mjs'],root);
  const preparation=new URL('./canonical-environment.ts',import.meta.url);
  writeFileSync(join(gate,'canonical-environment.ts'),generatedJavaScript(
    `export * from ${JSON.stringify(preparation.href)};
export async function sealOracleRun(planned) { return planned; }`));
  symlinkSync(new URL('./times.tsv',import.meta.url).pathname,join(gate,'times.tsv'));
  const quote=(value:string)=>"'"+value.replaceAll("'","'\\''")+"'";
  const listed=spawnTest('sh',[new URL('./all.sh',import.meta.url).pathname,'--list'],{encoding:'utf8'});
  assert.equal(listed.status,0,listed.stderr);
  const script=join(gate,'fixture-step.mjs');
  writeFileSync(script,generatedJavaScript(`import fs from 'node:fs';
const root=process.cwd(),tmp=process.env.TMPDIR;
${body}
`));
  writeGateFixtureScript(join(gate,'all.sh'),`#!/bin/sh
if [ "$1" = --list ]; then
cat <<'NAMES'
${listed.stdout.trim()}
NAMES
else
  exec ${quote(process.execPath)} ${quote(script)}
fi
`);
  const base={...fixtureEnvironment(t),HOME:join(run,'home')};
  const directory=join(base.HOME,'.cache/tree-writes');
  const planned=gateEnvironment(base,{run:directory,oracleRoot:root,owned:{NTS_GATE_STEPS:'rustfmt',CARGO_TARGET_DIR:join(root,'target'),...memory}});
  const unit='nts-1108-tree-writes-'+run.split('/').pop()!+'.service';
  t.after(()=>{spawnTest('systemctl',['--user','stop',unit],{encoding:'utf8'});});
  const actual=spawnTest('systemd-run',['--user','--quiet','--pipe','--wait','--collect','--unit='+unit,
    '-p','LimitCORE=0','-p','Nice=19','-p','CPUWeight=20','-p','RuntimeMaxSec=90s','--working-directory='+root,
    ...Object.entries(planned.env).flatMap(([key,value])=>value===undefined?[]:['--setenv='+key+'='+value]),
    'taskset','-c','0-3,6-31',process.execPath,join(gate,'run.mjs')],{env:fixtureEnvironment(t),encoding:'utf8'});
  const summary=JSON.parse(readFileSync(join(directory,'summary.json'),'utf8'));
  return {status:actual.status,output:actual.stdout+actual.stderr,summary,step:summary.steps[0]};
}

test('a step that writes <root>/.nts/x fails, by name',t=>{
  const {status,output,step,summary}=gateRun(t,'tree-writer',`fs.mkdirSync(root+'/.nts');fs.writeFileSync(root+'/.nts/x','lock');`);
  assert.equal(status,1,output);
  assert.equal(step.verdict,'FAIL',output);
  assert.match(step.reason,/wrote inside the checked tree: created \.nts/);
  assert.deepEqual(step.tree_writes.map((w:{path:string})=>w.path).sort(),['.','.nts','.nts/x']);
  assert.match(readFileSync(step.log,'utf8'),/tree write: created \.nts\/x inside the checked tree at /);
  assert.equal(summary.verdict,'red');
});

test('a step that writes only its own target and temporary passes',t=>{
  const {status,output,step,summary}=gateRun(t,'tree-own-target',
    `fs.mkdirSync(root+'/target/debug',{recursive:true});fs.writeFileSync(root+'/target/debug/x','built');fs.writeFileSync(tmp+'/scratch','');`);
  assert.equal(status,0,output);
  assert.equal(step.verdict,'PASS',output);
  assert.deepEqual(summary.tree_writes.shared,[]);
  assert.equal(summary.verdict,'green');
});

test('a file made and removed again still fails the step, through its directory',t=>{
  const {status,output,step}=gateRun(t,'tree-transient',`fs.writeFileSync(root+'/tooling/transient','');fs.rmSync(root+'/tooling/transient');`);
  assert.equal(status,1,output);
  assert.equal(step.verdict,'FAIL',output);
  assert.match(step.reason,/changed the membership of tooling\//);
});

test('a write with a preserved old mtime reds the run and blames no step alone',t=>{
  const {status,output,step,summary}=gateRun(t,'tree-preserved',`fs.writeFileSync(root+'/copied','');fs.utimesSync(root+'/copied',new Date('2001-01-01'),new Date('2001-01-01'));`);
  assert.equal(status,1,output);
  // The root directory's own mtime is real and inside the step's window: its
  // membership change is the step's. The file's preserved time proves nothing.
  assert.equal(step.verdict,'FAIL',output);
  assert.ok(!step.tree_writes.some((w:{path:string})=>w.path==='copied'),JSON.stringify(step.tree_writes));
  assert.deepEqual(summary.tree_writes.shared.map((w:{path:string;candidates:string[]})=>[w.path,w.candidates]),[['copied',['rustfmt']]]);
  assert.match(output,/tree write: created copied inside the checked tree at 2001-01-01T00:00:00.000Z; written by one of: rustfmt/);
});
