// The tree-write audit: a step that writes inside the checked tree fails by
// name; one that writes only its own outputs passes; a write no single step is
// proved to have made fails every step that may have made it; an audit that
// cannot list the tree holds the run's passing steps.
import assert from 'node:assert/strict';
import {test} from 'node:test';
import {lstatSync,mkdirSync,readFileSync,readdirSync,readlinkSync,rmSync,symlinkSync,utimesSync,writeFileSync,chmodSync} from 'node:fs';
import {startTreeWalker} from './tree-walker.ts';
import {dirname,join} from 'node:path';
import {KNOWN_WRITERS,TreeAuditError,TreeWriteAudit,coveredWrites,diffListings,knownPathPattern,knownWriteLines,listTree,sanctionedOutputs,sharedWriteLines,stepWriteReason,type KnownWriter,type TreeEntry,type TreeListing,type TreeWalkIo} from './tree-writes.ts';
import {readMeasuredRun,verdictOf} from '../full-check/measure.ts';
import {gateInterruption} from '../landing/run.ts';
import {FAIL_FAST_STOP} from './fail-fast.ts';
import {instrumentPolicy} from './step-result.ts';
import {gateEnvironment} from './canonical-environment.ts';
import {gateFixtureMemory,writeGateFixtureScript} from './fixed-members-fixture.ts';
import {copyModuleClosure,overrideStagedModule} from './module-closure-fixture.ts';
import {scratchRepo} from '../landing/scratch-repo.ts';
import {spawnTest} from './test-wait.ts';
import {spawnTestUnit} from './test-unit.ts';
import {fixtureEnvironment} from './test-environment.ts';
import {testScratch} from './test-scratch.ts';
import {generatedJavaScript} from './generated-javascript.ts';
import {HostStateError} from './host-state.ts';
import {hostObservations} from './host-observations.ts';
import {OOM_SCORE,oomRank,RANK_SLICES} from './ranks.ts';
import {requireOwnUnit,startBoundSlice} from './scopes/bound-slice.ts';
import {ancestorOoms,killCause,memoryEvents,type KillCause} from './scopes/step-scope.ts';
import {newToolingSlice,stopToolingSlice,toolingSlice,toolingSliceArgs} from './tooling-slice.ts';
import {userManagerExit} from './user-manager.ts';

const entry=(mtimeMs:number,kind:'file'|'directory'='file')=>({kind,size:1,mtimeNs:BigInt(mtimeMs)*1_000_000n,ctimeNs:BigInt(mtimeMs)*1_000_000n,ino:1n,birthNs:1n});

/** An audit over listings the test supplies, on a clock the test turns. */
function audited(known:readonly KnownWriter[]=[]){
  let now=1_000,listing:TreeListing=new Map([['.',entry(0,'directory')]]);
  const audit=new TreeWriteAudit('/tree',{excluded:[],clock:()=>now,list:()=>new Map(listing),known});
  return {audit,at:(ms:number)=>{now=ms;},write:(path:string,mtimeMs:number)=>{listing.set(path,entry(mtimeMs));}};
}
const paths=(writes:{path:string}[])=>writes.map(w=>w.path);

test('a write inside exactly one step window, after the last listing, is that step\'s alone',async()=>{
  const {audit,at,write}=audited();
  await audit.begin();
  at(2_000);audit.started('a');
  at(3_000);audit.started('b');
  at(4_000);audit.ended('b');await audit.scan();
  at(5_000);write('.nts/x',4_500);audit.ended('a');await audit.scan();
  assert.deepEqual(audit.takeWrites('a'),{sole:[{path:'.nts/x',change:'created',kind:'file',atMs:4_500}],shared:[]});
  assert.deepEqual(audit.takeWrites('b'),{sole:[],shared:[]});
  assert.equal(audit.clean,true);
});

test('overlapping windows hold the write against every candidate, each naming the others',async()=>{
  const {audit,at,write}=audited();
  await audit.begin();
  at(2_000);audit.started('a');
  at(3_000);audit.started('b');
  at(4_000);write('.nts/x',3_500);audit.ended('b');await audit.scan();
  assert.deepEqual(audit.shared.map(w=>[w.path,w.candidates]),[['.nts/x',['a','b']]]);
  const b=audit.takeWrites('b');
  assert.deepEqual([b.sole,paths(b.shared)],[[],['.nts/x']]);
  assert.equal(stepWriteReason('b',b),'wrote inside the checked tree, or one of a did: created .nts/x');
  // `a` still runs: its share waits for its own end.
  assert.deepEqual(audit.unclaimed(),['a']);
  assert.deepEqual(paths(audit.takeWrites('a').shared),['.nts/x']);
  assert.equal(audit.clean,false);
});

test('a preserved old mtime is never pinned on the one step that ran',async()=>{
  const {audit,at,write}=audited();
  await audit.begin();
  at(2_000);audit.started('a');
  at(3_000);write('copied',5);audit.ended('a');await audit.scan();
  const a=audit.takeWrites('a');
  assert.deepEqual([a.sole,paths(a.shared)],[[],['copied']]);
  assert.deepEqual(audit.shared.map(w=>[w.path,w.candidates]),[['copied',['a']]]);
});

test('a time later than the listing that found it is not proof either',async()=>{
  const {audit,at,write}=audited();
  await audit.begin();
  at(2_000);audit.started('a');
  at(3_000);write('touched',9_000);audit.ended('a');await audit.scan();
  assert.deepEqual(audit.takeWrites('a').sole,[]);
  assert.equal(audit.shared.length,1);
});

test('a write after the last step drained names no step: something outside the run made it',async()=>{
  const {audit,at,write}=audited();
  await audit.begin();
  at(2_000);audit.started('a');
  // A step ending in the same millisecond a listing starts may still be its writer.
  at(3_000);audit.ended('a');at(3_001);await audit.scan();
  at(4_000);write('late',3_500);await audit.scan();
  assert.deepEqual(audit.unattributed.map(w=>[w.path,w.candidates]),[['late',[]]]);
  assert.deepEqual(audit.unclaimed(),[]);
  assert.match(sharedWriteLines(audit)[0]!,/created late .*written by one of: no step \(after the last step drained\): the run's passing steps are held/);
});

test('scans requested while one lists share the next listing, which starts after them',async()=>{
  let now=1_000,calls=0,release:(()=>void)|undefined;
  const listing:TreeListing=new Map([['.',entry(0,'directory')]]);
  const audit=new TreeWriteAudit('/tree',{excluded:[],clock:()=>now,list:async()=>{calls++;if(calls===2)await new Promise<void>(r=>{release=r;});return new Map(listing);}});
  await audit.begin();
  audit.started('a');audit.started('b');audit.started('c');
  now=2_000;audit.ended('a');const first=audit.scan();
  await new Promise(r=>setImmediate(r));
  now=3_000;listing.set('x',entry(2_500));audit.ended('b');const second=audit.scan();
  audit.ended('c');const third=audit.scan();
  assert.equal(second,third);
  release!();await Promise.all([first,second,third]);
  assert.equal(calls,3);
  assert.deepEqual(audit.shared.map(w=>[w.path,w.candidates]),[['x',['a','b','c']]]);
});

test('a step started while a listing runs is one of that interval\'s candidates',async()=>{
  let now=1_000,release:(()=>void)|undefined,calls=0;
  const listing:TreeListing=new Map([['.',entry(0,'directory')]]);
  const audit=new TreeWriteAudit('/tree',{excluded:[],clock:()=>now,list:async()=>{calls++;if(calls===2)await new Promise<void>(r=>{release=r;});return new Map(listing);}});
  await audit.begin();
  now=2_000;audit.started('a');audit.started('b');
  now=3_000;audit.ended('b');const scanned=audit.scan();
  await new Promise(r=>setImmediate(r));
  // b's slot went to c while b's listing runs; c writes before the listing reaches the path.
  now=3_100;audit.started('c');listing.set('.nts/x',entry(3_200));
  now=3_300;release!();await scanned;
  assert.deepEqual(audit.shared.map(w=>[w.path,w.candidates]),[['.nts/x',['a','b','c']]]);
  assert.deepEqual(paths(audit.takeWrites('c').shared),['.nts/x']);
});

test('a removal is dated by its nearest surviving ancestor, and a directory\'s membership is a change of its own',()=>{
  const before:TreeListing=new Map([['.',entry(0,'directory')],['d',entry(0,'directory')],['d/f',entry(0)],['d/e',entry(0,'directory')],['d/e/g',entry(0)]]);
  const after:TreeListing=new Map([['.',entry(0,'directory')],['d',entry(7,'directory')]]);
  assert.deepEqual(diffListings(before,after).map(c=>[c.change,c.path,c.atMs]),[['removed','d/e',7],['removed','d/e/g',7],['removed','d/f',7],['modified','d',7]]);
});

test('an entry re-created at the same path is a replacement, even on the inode it had',()=>{
  const before:TreeListing=new Map([['.',entry(0,'directory')],['t',entry(0,'directory')],['u',entry(0,'directory')],['f',entry(0)]]);
  const after:TreeListing=new Map<string,TreeEntry>([['.',entry(5,'directory')],['t',{...entry(5,'directory'),ino:2n}],['u',{...entry(5,'directory'),birthNs:5n}],['f',entry(6)]]);
  assert.deepEqual(diffListings(before,after).map(c=>[c.path,c.replaced??false]),[['f',false],['.',false],['t',true],['u',true]]);
});

test('the walk sees a directory removed and made again as replaced',async t=>{
  const root=testScratch(t,'tree-recreate');
  mkdirSync(join(root,'target'),{recursive:true});writeFileSync(join(root,'target/x'),'');
  const before=listTree(root,[]);
  rmSync(join(root,'target'),{recursive:true});mkdirSync(join(root,'target'));writeFileSync(join(root,'target/x'),'');
  const replaced=diffListings(before,listTree(root,[])).find(c=>c.path==='target');
  assert.equal(replaced?.replaced,true,JSON.stringify(replaced));
});

test('a directory turned unreadable is a change dated by its ctime, and what it hides is not removed',()=>{
  const before:TreeListing=new Map([['.',entry(0,'directory')],['d',entry(0,'directory')],['d/f',entry(0)]]);
  const after:TreeListing=new Map<string,TreeEntry>([['.',entry(0,'directory')],['d',{...entry(0,'directory'),ctimeNs:9_000_000n,unreadable:'EACCES'}]]);
  assert.deepEqual(diffListings(before,after).map(c=>[c.change,c.path,c.atMs,c.reason]),[['unreadable','d',9,'EACCES']]);
});

test('the walk excludes the sanctioned outputs, records links without following them, and walks around an unreadable entry',async t=>{
  const root=testScratch(t,'tree-walk');
  mkdirSync(join(root,'target/debug'),{recursive:true});writeFileSync(join(root,'target/debug/x'),'');
  mkdirSync(join(root,'src'));writeFileSync(join(root,'src/a.ts'),'');
  const outside=testScratch(t,'tree-walk-outside');writeFileSync(join(outside,'big'),'');
  symlinkSync(outside,join(root,'third_party'));
  const listing=listTree(root,sanctionedOutputs(root,join(root,'target')));
  assert.deepEqual([...listing.keys()].sort(),['.','src','src/a.ts','third_party']);
  assert.equal(listing.get('third_party')?.link,outside);
  mkdirSync(join(root,'locked/inner'),{recursive:true});writeFileSync(join(root,'locked/inner/f'),'');chmodSync(join(root,'locked'),0o000);
  mkdirSync(join(root,'unsearchable'));writeFileSync(join(root,'unsearchable/f'),'');chmodSync(join(root,'unsearchable'),0o444);
  try {
    const locked=listTree(root,['target']);
    assert.deepEqual([...locked.keys()].sort(),['.','locked','src','src/a.ts','third_party','unsearchable']);
    assert.match(locked.get('locked')!.unreadable!,/EACCES/);
    assert.match(locked.get('unsearchable')!.unreadable!,/EACCES/);
  } finally { chmodSync(join(root,'locked'),0o755);chmodSync(join(root,'unsearchable'),0o755); }
  chmodSync(root,0o000);
  try { assert.throws(()=>listTree(root,['target']),/the tree audit cannot read the tree/); }
  finally { chmodSync(root,0o755); }
});

test('a directory\'s entry is the stat that brackets the read of its members',t=>{
  // A writer adds d/new after the walk stat'ed d from its parent and before
  // it reads d: the listing must hold d at the mtime that goes with d/new,
  // or the next listing sees d's membership move with no member that did.
  const root=testScratch(t,'tree-bracket');
  mkdirSync(join(root,'d'));writeFileSync(join(root,'d/old'),'');
  const stale=lstatSync(join(root,'d'),{bigint:true});
  let added=false;
  const io:TreeWalkIo={lstat:path=>lstatSync(path,{bigint:true}),readlink:path=>readlinkSync(path),
    readdir:path=>{if(path===join(root,'d')&&!added){added=true;writeFileSync(join(root,'d/new'),'');}return readdirSync(path);}};
  const listing=listTree(root,[],io);
  assert.ok(listing.has('d/new'));
  assert.notEqual(listing.get('d')!.mtimeNs,stale.mtimeNs,'the stat before the read would have been kept');
  assert.equal(listing.get('d')!.mtimeNs,lstatSync(join(root,'d'),{bigint:true}).mtimeNs);
  assert.deepEqual(diffListings(listing,listTree(root,[])),[]);
  // A member added between the read and the stat after it is read again.
  let late=false;
  const racing:TreeWalkIo={...io,readdir:path=>{const names=readdirSync(path);if(path===join(root,'d')&&!late){late=true;writeFileSync(join(root,'d/later'),'');}return names;}};
  const again=listTree(root,[],racing);
  assert.ok(again.has('d/later'));
  assert.deepEqual(diffListings(again,listTree(root,[])),[]);
});

for (const kind of ['file','link','directory'] as const) {
  test(`the walk refreshes the parent when a listed ${kind} vanishes`,t=>{
    const root=testScratch(t,'tree-vanish');
    const dir=join(root,'d'), lock=join(dir,'lock');
    mkdirSync(dir);writeFileSync(join(dir,'keep'),'');
    if (kind==='file') writeFileSync(lock,'');
    else if (kind==='link') symlinkSync('keep',lock);
    else mkdirSync(lock);
    utimesSync(dir,1000,1000);
    const remove=()=>{
      rmSync(lock,{recursive:kind==='directory'});
      utimesSync(dir,2000,2000);
    };
    const io:TreeWalkIo={
      lstat:path=>{if (path===lock && kind==='file') remove();return lstatSync(path,{bigint:true});},
      readlink:path=>{if (path===lock && kind==='link') remove();return readlinkSync(path);},
      readdir:path=>{if (path===lock && kind==='directory') remove();return readdirSync(path);},
    };
    const listing=listTree(root,[],io);
    assert.ok(listing.has('d/keep'));
    assert.ok(!listing.has('d/lock'));
    assert.deepEqual(diffListings(listing,listTree(root,[])),[]);
  });
}

test('the walk brackets a refreshed member list and reuses the surviving subtree',t=>{
  const root=testScratch(t,'tree-refresh');
  const keep=join(root,'keep'), old=join(root,'old'), lock=join(root,'trigger');
  mkdirSync(keep);mkdirSync(join(old,'inner'),{recursive:true});
  writeFileSync(join(keep,'file'),'');writeFileSync(join(old,'inner/file'),'');writeFileSync(lock,'');
  utimesSync(root,1000,1000);
  let removed=false, added=false;
  let keepReads=0, oldReads=0;
  const io:TreeWalkIo={
    lstat:path=>{
      if (path===join(keep,'file')) keepReads++;
      if (path===join(old,'inner/file')) oldReads++;
      if (path===lock) {
        rmSync(lock);rmSync(old,{recursive:true});utimesSync(root,2000,2000);removed=true;
      }
      return lstatSync(path,{bigint:true});
    },
    readlink:readlinkSync,
    readdir:path=>{
      const names=readdirSync(path).sort();
      if (path===root && removed && !added) {
        writeFileSync(join(root,'new'),'');utimesSync(root,3000,3000);added=true;
      }
      return names;
    },
  };
  const listing=listTree(root,[],io);
  assert.ok(listing.has('new'));
  assert.deepEqual(diffListings(listing,listTree(root,[])),[]);
  assert.equal(oldReads,1,'the departed subtree was visited before it disappeared');
  assert.equal(keepReads,1,'the refresh reuses the surviving subtree');
});

test('the walk keeps the observed members and latest parent stat under sustained churn',t=>{
  const root=testScratch(t,'tree-churn');
  const dir=join(root,'d'), lock=join(dir,'lock');
  mkdirSync(dir);writeFileSync(join(dir,'keep'),'');
  let reads=0, removals=0, stamp=1000;
  const touchDir=()=>{ stamp++;utimesSync(dir,stamp,stamp); };
  const io:TreeWalkIo={
    lstat:path=>{
      if (path===lock) {
        removals++;
        rmSync(lock);touchDir();
      }
      return lstatSync(path,{bigint:true});
    },
    readlink:readlinkSync,
    readdir:path=>{
      if (path===dir) {
        assert.ok(++reads<40,'the refresh must stop retrying');
        writeFileSync(lock,'');touchDir();
      }
      return readdirSync(path);
    },
  };
  const listing=listTree(root,[],io);
  assert.ok(removals>1,'each traversal attempt saw the transient member disappear');
  assert.deepEqual([...listing.keys()].sort(),['.','d','d/keep']);
  assert.equal(listing.get('d')!.mtimeNs,lstatSync(dir,{bigint:true}).mtimeNs);
});

test('only a permission refusal is the tree\'s state; any other walk error fails the listing',t=>{
  const root=testScratch(t,'tree-errors');mkdirSync(join(root,'d'));
  const failing=(code:string):TreeWalkIo=>({lstat:path=>lstatSync(path,{bigint:true}),readlink:path=>readlinkSync(path),
    readdir:path=>{if(path===join(root,'d'))throw Object.assign(new Error(`${code}: on d`),{code});return readdirSync(path);}});
  assert.match(listTree(root,[],failing('EACCES')).get('d')!.unreadable!,/EACCES/);
  assert.match(listTree(root,[],failing('EPERM')).get('d')!.unreadable!,/EPERM/);
  for(const code of ['EMFILE','ENFILE','EIO','ENOMEM'])assert.throws(()=>listTree(root,[],failing(code)),(error:unknown)=>error instanceof TreeAuditError&&new RegExp(`cannot read d: ${code}`).test((error as Error).message),code);
});

test('the walker thread compares as listTree and diffListings do, fails a listing as the audit\'s own, and stops by message',async t=>{
  const root=testScratch(t,'tree-walker');
  mkdirSync(join(root,'src'));writeFileSync(join(root,'src/a.ts'),'');symlinkSync('src',join(root,'link'));
  const tree=join(root,'src');
  const lines:string[]=[];
  const walker=startTreeWalker({...fixtureEnvironment(t),...gateFixtureMemory(join(root,'memory'),root)},line=>lines.push(line));
  try {
    // The first listing is the baseline; the next names what changed since, as listTree and diffListings would.
    const before=listTree(tree,[]);
    assert.deepEqual(await walker.list(tree,[]),{changes:[],unreadable:[]});
    writeFileSync(join(tree,'b.ts'),'');
    const listed=await walker.list(tree,[]);
    assert.deepEqual(listed,{changes:diffListings(before,listTree(tree,[])),unreadable:[]});
    assert.deepEqual(listed.changes.map(c=>[c.change,c.path]),[['created','b.ts'],['modified','.']]);
    await assert.rejects(walker.list(join(root,'missing'),[]),(error:unknown)=>error instanceof TreeAuditError&&/cannot read the tree/.test((error as Error).message));
  } finally { walker.stop(); }
  await walker.closed;
  assert.ok(lines.some(line=>/^worker drain: .*"label":"tree walker","stage":"exit".*"problem":null/.test(line)),lines.join('\n'));
  await assert.rejects(walker.list(root,[]),/the tree audit's walker exited/);
});

test('an entry unreadable before the first step fails the audit by name',async()=>{
  const listing:TreeListing=new Map<string,TreeEntry>([['.',entry(0,'directory')],['locked',{...entry(0,'directory'),unreadable:'EACCES: permission denied'}]]);
  const audit=new TreeWriteAudit('/tree',{excluded:[],list:()=>listing});
  await audit.begin();
  assert.match(audit.failure!,/cannot read locked \(EACCES: permission denied\) before the first step/);
});

test('a known-writer pattern: `*` stays in one segment, `**` spans whole segments, none included',()=>{
  const nts=knownPathPattern('tests/interop/**/.nts/**');
  for(const path of ['tests/interop/a/.nts','tests/interop/a/.nts/cache/x','tests/interop/a/escape/.nts/x'])assert.ok(nts.test(path),path);
  for(const path of ['tests/interop/.ntsx','tests/interop/a/src/x.ts','tests/interop/a/node_modules','tests/other/a/.nts/x'])assert.ok(!nts.test(path),path);
  const one=knownPathPattern('tests/refusals/*/node_modules/@nts/**');
  assert.ok(one.test('tests/refusals/f/node_modules/@nts/gi-gtk'));
  assert.ok(!one.test('tests/refusals/f/g/node_modules/@nts/gi-gtk'));
  assert.ok(knownPathPattern('results/suite/corpus.md').test('results/suite/corpus.md'));
  assert.ok(!knownPathPattern('results/suite/corpus.md').test('results/suite/corpusXmd'));
  for(const bad of ['','/abs','a/../b','a//b','a/x**'])assert.throws(()=>knownPathPattern(bad),/not a tree path pattern/);
});

test('a known writer covers its own paths from its own steps, and a directory only through what changed in it',()=>{
  const writers:KnownWriter[]=[{issue:7,steps:['interop'],paths:['tests/interop/**/.nts/**','tests/interop/f/target/**']}];
  const at=(path:string,change:'created'|'modified'|'removed'|'unreadable',kind:'file'|'directory',candidates:string[])=>({path,change,kind,candidates});
  const covered=coveredWrites([
    at('tests/interop/a/.nts/x','created','file',['interop','tests']),
    at('tests/interop/a/.nts','created','directory',['interop']),
    at('tests/interop/a','modified','directory',['interop']),
    at('tests/interop/b/.nts/x','created','file',['tests']),
    at('tests/interop/b','modified','directory',['tests']),
    at('tests/interop/c/.nts/x','created','file',['interop']),
    at('tests/interop/c/stray','created','file',['interop']),
    at('tests/interop/c','modified','directory',['interop']),
    // Content rewritten in place moves no directory's mtime: d's own change is unexplained.
    at('tests/interop/d/.nts','modified','file',['interop']),
    at('tests/interop/d','modified','directory',['interop']),
    at('tests/interop/e/.nts','unreadable','directory',['interop']),
    // `rm -rf target && mkdir target`: the same path, another inode, so f's membership moved.
    {...at('tests/interop/f/target','modified','directory',['interop']),replaced:true as const},
    at('tests/interop/f','modified','directory',['interop']),
    at('build/node-deps','modified','directory',['interop']),
  ],writers);
  assert.deepEqual([...covered].sort(),[['tests/interop/a',7],['tests/interop/a/.nts',7],['tests/interop/a/.nts/x',7],['tests/interop/c/.nts/x',7],['tests/interop/d/.nts',7],['tests/interop/f',7],['tests/interop/f/target',7]]);
});

test('a known write is reported with its issue and leaves the run clean; a write beside it is not excused',async()=>{
  const {audit,at,write}=audited([{issue:9,steps:['a'],paths:['results/x.md']}]);
  await audit.begin();
  at(2_000);audit.started('a');
  at(3_000);write('results/x.md',2_500);write('results/y.md',2_500);audit.ended('a');await audit.scan();
  assert.deepEqual(audit.known.map(w=>[w.path,w.issue,w.candidates]),[['results/x.md',9,['a']]]);
  assert.deepEqual(paths(audit.takeWrites('a').sole),['results/y.md']);
  assert.equal(audit.clean,true);
});

test('an excused change to a tracked file is still named as one',async()=>{
  let now=1_000;const listing:TreeListing=new Map([['.',entry(0,'directory')],['results',entry(0,'directory')],['results/x.md',entry(0)],['results/new.md',entry(0)]]);
  listing.delete('results/new.md');
  const audit=new TreeWriteAudit('/tree',{excluded:[],clock:()=>now,list:()=>new Map(listing),tracked:new Set(['results/x.md']),
    known:[{issue:9,steps:['a'],paths:['results/*.md']}]});
  await audit.begin();
  now=2_000;audit.started('a');
  now=3_000;listing.set('results/x.md',entry(2_500));listing.set('results/new.md',entry(2_500));listing.set('results',entry(2_500,'directory'));audit.ended('a');await audit.scan();
  assert.equal(audit.clean,true);
  assert.deepEqual(audit.known.map(w=>[w.path,w.tracked]),[['results/new.md',false],['results/x.md',true],['results',false]]);
  const lines=knownWriteLines(audit);
  assert.match(lines[0]!,/^tracked file changed \(excused by #9\): modified results\/x\.md inside the checked tree at .*; written by one of: a$/);
  assert.match(lines[1]!,/^tree write, known \(#9\): 3 writes inside the checked tree, such as results\/new\.md, results\/x\.md; written by one of: a$/);
  assert.equal(lines.length,2);
});

test('an unknown tracked set fails the audit rather than hiding a tracked change',async()=>{
  const audit=new TreeWriteAudit('/tree',{excluded:[],list:()=>new Map(),tracked:{error:'git ls-files exited 128'}});
  await audit.begin();
  assert.equal(audit.clean,false);
  assert.match(audit.failure!,/cannot list the tracked files: git ls-files exited 128/);
});

test('every known writer names an issue, real steps and narrow patterns',()=>{
  const listed=spawnTest('sh',[new URL('./all.sh',import.meta.url).pathname,'--list'],{encoding:'utf8'});
  assert.equal(listed.status,0,listed.stderr);
  const steps=new Set(listed.stdout.split(/\s+/).filter(Boolean));
  for(const writer of KNOWN_WRITERS){
    const name=JSON.stringify(writer);
    assert.ok(Number.isSafeInteger(writer.issue)&&writer.issue>0,`${name} names no issue`);
    assert.ok(writer.steps.length>0&&writer.steps.every(step=>steps.has(step)),`${name} names a step all.sh does not run`);
    assert.ok(writer.paths.length>0,`${name} names no path`);
    for(const path of writer.paths){knownPathPattern(path);assert.ok(!path.startsWith('**')&&!path.startsWith('*'),`${path} is not anchored in a directory`);}
  }
  assert.equal(new Set(KNOWN_WRITERS.map(w=>w.issue+' '+w.paths.join(' '))).size,KNOWN_WRITERS.length);
});

// Readiness files order the steps and listings. The run's unit bounds a wait that never ends.
const waitForFileSource=`const until=path=>new Promise(resolve=>{
  const dir=path.slice(0,path.lastIndexOf('/'));
  const done=()=>{if(fs.existsSync(path)){watcher.close();resolve();}};
  const watcher=fs.watch(dir,done);
  done();
});`;

type FirstDrain='rustfmt'|'format';

/** Hold the first post-drain listing until records enters, then permit its write after format drains. */
function stageSlotHandoff(gate:string,run:string,first:FirstDrain){
  // Give rustfmt the regular slot and format the rider place using private estimates.
  writeFileSync(join(gate,'times.tsv'),'rustfmt\t10\t10\t1\nformat\t5\t5\t1\nrecords\t1\t1\t1\n');
  const runner=join(gate,'run.mjs'),source=readFileSync(runner,'utf8');
  const auditImport=" from './tree-writes.ts';";
  assert.ok(source.includes(auditImport));
  writeFileSync(runner,source.replace(auditImport," from './fixture-slot-audit.mjs';"));
  writeFileSync(join(gate,'fixture-slot-audit.mjs'),generatedJavaScript(`import assert from 'node:assert/strict';
import fs from 'node:fs';
import {TreeWriteAudit as Audit} from './tree-writes.ts';
export * from './tree-writes.ts';
${waitForFileSource}
const run=${JSON.stringify(run)};
export class TreeWriteAudit extends Audit {
  constructor(root, options) {
    let tick=0, scans=0, firstListed=false;
    const drained=[];
    // Timestamp the fixture's real write between audit events, even when the
    // events would share a wall-clock millisecond.
    const allowWrite=()=>{
      if(firstListed && drained.includes('format')) {
        fs.writeFileSync(run+'/write-time',String((tick+1000)/1000));
        fs.renameSync(run+'/write-time',run+'/write-ready');
      }
    };
    super(root, {...options, clock:()=>tick+=2000, lister:async (...args)=>{
      const scan=++scans;
      if(scan===2) await until(run+'/records-ready');
      if(scan===3) await until(run+'/late-written');
      const listed=await options.lister(...args);
      if(scan===2) {firstListed=true;allowWrite();}
      return listed;
    }});
    this.started=step=>{
      if(step==='records') {
        assert.deepEqual(drained,[${JSON.stringify(first)}]);
        assert.equal(firstListed,false);
      }
      super.started(step);
    };
    this.ended=step=>{
      super.ended(step);
      drained.push(step);
      if(step==='format') allowWrite();
    };
  }
}`));
}

function fixtureUnitOutput(unit:string,actual:ReturnType<typeof spawnTestUnit>,oom:()=>KillCause|null){
  const output=actual.stdout+actual.stderr;
  const service=actual.terminal?.service;
  if(actual.status===0&&!service)return output;
  const reason=service
    ? `${service.result} (ExecMainCode=${service.code}, ExecMainStatus=${service.status})`
    : userManagerExit(actual);
  const evidence=`${output}\nfixture unit ${unit}: ${reason}\n`;
  if(!service||(service.result==='exit-code'&&service.code===1))return evidence;
  if(service.result!=='oom-kill')throw Error(evidence);
  let cause:KillCause|null;
  try{cause=oom();}
  catch(error){throw Error(evidence+`fixture OOM evidence could not be read: ${String(error)}\n`,{cause:error});}
  if(cause==='machine')throw new HostStateError('tooling-setup',evidence+'the machine OOM killer ended the fixture without a cgroup memory limit hit');
  throw Error(evidence+(cause?`fixture killed at a cgroup memory limit (${cause})\n`:'fixture OOM kill has no matching cgroup event evidence\n'));
}

/** Give the runner the enclosing rank and retain its memory events after exit. */
function runGateFixtureUnit(unit:string,args:string[],env:NodeJS.ProcessEnv){
  const rank=oomRank('agent'),slice=newToolingSlice(true,env,rank);
  const group=startBoundSlice(slice,requireOwnUnit(),{rank});
  try{
    const host=hostObservations({});
    const before=ancestorOoms(host,group);
    const actual=spawnTestUnit(['--quiet','--pipe','--wait','--collect','--unit='+unit,
      ...toolingSliceArgs({...env,NTS_TOOLING_SLICE:slice},rank),
      '-p','LimitCORE=0','-p','Nice=19','-p','CPUWeight=20',...args],{env});
    const output=fixtureUnitOutput(unit,actual,()=>killCause(memoryEvents(group),before,ancestorOoms(host,group)));
    return {status:actual.status,output,rank,slice};
  }finally{stopToolingSlice(slice);}
}

/**
 * One gate run in its own unit, over a fixture all.sh whose steps all run
 * `body` (`step` is the step's name, `run` the run directory they share).
 */
function gateRun(t:import('node:test').TestContext,name:string,body:string,{known=[],steps='rustfmt',before,slotHandoff,recordTimes=false,killAfterSummary=false,failFastReport=false}:{known?:readonly KnownWriter[];steps?:string;before?:(root:string)=>void;slotHandoff?:FirstDrain;recordTimes?:boolean;killAfterSummary?:boolean;failFastReport?:boolean}={}){
  const {dir:run,root}=scratchRepo(t,name),gate=join(root,'tooling/gate');
  const memory=gateFixtureMemory(join(run,'memory'),root);
  mkdirSync(gate,{recursive:true});
  copyModuleClosure(['tooling/gate/run.mjs'],root);
  // The fixture's own known writers, in place of the tree's.
  const audit=join(gate,'tree-writes.ts'),source=readFileSync(audit,'utf8');
  const list=/^export const KNOWN_WRITERS: readonly KnownWriter\[\] = \[(?:\]|$[\s\S]*?^\]);$/m;
  assert.match(source,list);
  writeFileSync(audit,source.replace(list,`export const KNOWN_WRITERS: readonly KnownWriter[] = ${JSON.stringify(known)};`));
  overrideStagedModule(root,'tooling/gate/canonical-environment.ts',staged=>generatedJavaScript(
    `export * from ${JSON.stringify(staged)};
export async function sealOracleRun(planned) { return planned; }`));
  const quote=(value:string)=>"'"+value.replaceAll("'","'\\''")+"'";
  const listed=spawnTest('sh',[new URL('./all.sh',import.meta.url).pathname,'--list'],{encoding:'utf8'});
  assert.equal(listed.status,0,listed.stderr);
  const script=join(gate,'fixture-step.mjs');
  writeFileSync(script,generatedJavaScript(`import fs from 'node:fs';
const root=process.cwd(),tmp=process.env.TMPDIR,step=process.env.NTS_GATE_STEP,run=process.env.NTS_GATE_RUN_DIR;
${waitForFileSource}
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
  const env=fixtureEnvironment(t),base={...env,HOME:join(run,'home')};
  const directory=join(base.HOME,'.cache/tree-writes');
  if(failFastReport) stageRacingFailures(root,directory);
  if(slotHandoff) stageSlotHandoff(gate,directory,slotHandoff);
  else if(recordTimes){
    const baseline=join(run,'times.tsv');
    writeFileSync(baseline,readFileSync(new URL('./times.tsv',import.meta.url)));
    symlinkSync(baseline,join(gate,'times.tsv'));
  }
  else symlinkSync(new URL('./times.tsv',import.meta.url).pathname,join(gate,'times.tsv'));
  const owned=slotHandoff?{NTS_GATE_SLOTS:'1'}:{};
  const parent=toolingSlice(env);
  const planned=gateEnvironment(base,{run:directory,oracleRoot:root,owned:{...owned,
    ...(recordTimes?{NTS_GATE_RECORD_TIMES:'1'}:{}),NTS_TOOLING_SLICE:parent,
    ...(failFastReport?{NTS_GATE_FAIL_FAST:'1'}:{}),
    NTS_GATE_STEPS:steps,CARGO_TARGET_DIR:join(root,'target'),...memory}});
  const preload=join(gate,'fixture-placement.mjs'),placement=join(run,'placement.json'),runner=join(gate,'run.mjs');
  const unit='nts-1359-tree-writes-'+run.split('/').pop()!+'.service';
  const summaryFile=join(directory,'summary.json');
  writeFileSync(preload,generatedJavaScript(`import {isMainThread} from 'node:worker_threads';
import {durableRecord} from './durable-record.ts';
import {hostObservations} from './host-observations.ts';
import {readOomScore} from './ranks.ts';
${killAfterSummary?killOnRedSummary(summaryFile,unit,runner):''}
${failFastReport?failSummaryTsv(join(directory,'summary.tsv'),runner):''}
if(isMainThread && process.argv[1]===${JSON.stringify(runner)}){
  durableRecord(${JSON.stringify(placement)},{
    group:hostObservations({}).ownCgroup(),
    score:readOomScore()
  });
}`));
  before?.(root);
  let clientEnv=env;
  if(killAfterSummary){
    // Reproduce a waiting client that reports both a payload failure and a
    // signal as exit 1. The real manager still owns the service result.
    const bin=join(run,'client-bin');
    mkdirSync(bin);
    writeFileSync(join(bin,'systemd-run'),'#!/bin/sh\n/usr/bin/systemd-run "$@" || exit 1\n',{mode:0o755});
    clientEnv={...env,PATH:`${bin}:${env.PATH}`};
  }
  const {status,output,rank,slice}=runGateFixtureUnit(unit,['--working-directory='+root,
    ...Object.entries(planned.env).flatMap(([key,value])=>value===undefined?[]:['--setenv='+key+'='+value]),
    'taskset','-c','0-3,6-31',process.execPath,'--import',preload,runner],clientEnv);
  assert.ok(lstatSync(summaryFile,{throwIfNoEntry:false}),output);
  const entered=JSON.parse(readFileSync(placement,'utf8')) as {group:string;score:number};
  assert.ok(entered.group.includes('/'+RANK_SLICES[rank]+'/'),entered.group);
  assert.ok(entered.group.endsWith('/'+slice+'/'+unit),entered.group);
  if(parent)assert.ok(entered.group.includes('/'+parent+'/'),entered.group);
  assert.equal(entered.score,OOM_SCORE[rank],entered.group);
  const summary=JSON.parse(readFileSync(summaryFile,'utf8'));
  const rows=new Map<string,StepRow>(summary.steps.map((row:StepRow)=>[row.name,row]));
  return {status,output,summary,step:summary.steps[0] as StepRow,rows};
}

/** The exit event gives the control a complete report and a live main process. */
function killOnRedSummary(summaryFile:string,unit:string,runner:string){
  return generatedJavaScript(`import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {testUserManager} from ${JSON.stringify(new URL('./test-unit.ts',import.meta.url).href)};
if(isMainThread && process.argv[1]===${JSON.stringify(runner)})process.once('exit',status=>{
  const summary=JSON.parse(readFileSync(${JSON.stringify(summaryFile)},'utf8'));
  assert.equal(status,1);
  assert.equal(summary.verdict,'red');
  assert.equal(summary.steps[0].verdict,'FAIL');
  assert.match(summary.steps[0].reason,/changed the membership of tooling\\//);
  const {PATH,DBUS_SESSION_BUS_ADDRESS,XDG_RUNTIME_DIR}=process.env;
  const killed=testUserManager('systemctl',['kill','--kill-whom=main','--signal=SIGKILL',${JSON.stringify(unit)}],{
    env:{PATH,DBUS_SESSION_BUS_ADDRESS,XDG_RUNTIME_DIR},
  });
  assert.equal(killed.status,0,killed.stderr);
});`);
}
/** Fail just the real writer's TSV call. The JSON report can still be written. */
function failSummaryTsv(path:string,runner:string){
  return generatedJavaScript(`import fs from 'node:fs';
import {syncBuiltinESMExports} from 'node:module';
if(isMainThread && process.argv[1]===${JSON.stringify(runner)}){
  const write=fs.writeFileSync;
  fs.writeFileSync=(path,...args)=>{
    if(path===${JSON.stringify(path)})throw Object.assign(Error('ENOSPC: no space left on device'),{code:'ENOSPC'});
    return write(path,...args);
  };
  syncBuiltinESMExports();
}`);
}
/** Hold rustfmt's listing until format has drained and entered the next scan. */
function stageRacingFailures(root:string,run:string){
  overrideStagedModule(root,'tooling/gate/tree-writes.ts',staged=>generatedJavaScript(`import fs from 'node:fs';
import {TreeWriteAudit as Audit} from ${JSON.stringify(staged)};
export * from ${JSON.stringify(staged)};
${waitForFileSource}
const run=${JSON.stringify(run)};
export class TreeWriteAudit extends Audit {
  constructor(root,options){
    let scans=0;
    super(root,{...options,lister:async (...args)=>{
      if(++scans===2)await until(run+'/format-drained');
      return options.lister(...args);
    }});
  }
  ended(step){
    super.ended(step);
    if(step==='rustfmt'||step==='format')fs.writeFileSync(run+'/'+step+'-drained','');
  }
}`));
}
type StepRow={name:string;verdict:string;reason:string;log:string;stopped?:boolean;tree_writes?:{path:string;change:string;candidates?:string[]}[];instrument?:{kind:string}};
/** What the full check and the landing read: the step rows, never the run's own verdict. */
function consumers(summary:{steps:StepRow[];interrupted?:unknown;fail_fast?:boolean}){
  const full=verdictOf(Object.fromEntries(summary.steps.map(row=>[row.name,row.verdict==='PASS'?'PASS':row.verdict==='FAIL'?'FAIL':'HELD'])));
  return {full,landing:gateInterruption(summary as Parameters<typeof gateInterruption>[0]).state,failed:summary.steps.filter(row=>row.verdict==='FAIL').map(row=>row.name).sort()};
}

test('a step that writes <root>/.nts/x fails, by name',t=>{
  const {status,output,step,summary}=gateRun(t,'tree-writer',`fs.mkdirSync(root+'/.nts');fs.writeFileSync(root+'/.nts/x','lock');`);
  assert.equal(status,1,output);
  assert.match(output,/fixture unit .*: exit-code \(ExecMainCode=1, ExecMainStatus=1\)/);
  assert.equal(step.verdict,'FAIL',output);
  assert.match(step.reason,/wrote inside the checked tree: created \.nts/);
  assert.deepEqual(step.tree_writes!.map(w=>w.path).sort(),['.','.nts','.nts/x']);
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
  assert.match(output,/^(?:\x1b\[32m)?green(?:\x1b\[0m)?$/m);
});

test('a failed required times write makes a passing run red before it exits',t=>{
  const {status,output,step,summary}=gateRun(t,'tree-times-write',`
    const baseline=fs.realpathSync(root+'/tooling/gate/times.tsv');
    fs.unlinkSync(baseline);
    fs.mkdirSync(baseline);
  `,{recordTimes:true});
  assert.equal(step.verdict,'PASS',output);
  assert.equal(summary.verdict,'red',output);
  assert.equal(status,1,output);
  assert.match(summary.report_failure,/gate report: could not record times in .*times\.tsv: .*EISDIR/);
  assert.match(output,/gate report: could not record times in .*times\.tsv: .*EISDIR/);
  assert.match(output,/^(?:\x1b\[31m)?red(?:\x1b\[0m)?$/m);
  assert.doesNotMatch(output,/^(?:\x1b\[32m)?green(?:\x1b\[0m)?$/m);
});

test('a report write failure survives fail-fast in the gate summary',t=>{
  const {status,output,rows,summary}=gateRun(t,'tree-fail-fast-report',`
    if(step==='rustfmt'){
      await until(run+'/format-ready');
      process.exitCode=1;
    }else if(step==='format'){
      fs.writeFileSync(run+'/format-ready','');
      await until(run+'/rustfmt-drained');
      process.exitCode=1;
    }else await until(run+'/never-released');
  `,{steps:'format rustfmt records',failFastReport:true});
  const reason='gate report: could not write summary.tsv: ENOSPC: no space left on device';
  assert.equal(status,1,output);
  assert.equal(summary.verdict,'red',output);
  assert.equal(summary.interrupted,FAIL_FAST_STOP,output);
  assert.deepEqual([...rows.keys()],['format','rustfmt','records'],output);
  assert.equal(rows.get('rustfmt')?.verdict,'FAIL',output);
  assert.equal(rows.get('format')?.verdict,'FAIL',output);
  assert.equal(rows.get('records')?.verdict,'NOT RUN',output);
  assert.equal(rows.get('records')?.stopped,true,output);
  assert.equal(summary.report_failure,reason,output);
  assert.equal(summary.fail_fast_step,'rustfmt',output);
  assert.deepEqual(gateInterruption(summary),{state:'report-failure',reason,first:'rustfmt'});
  const run=dirname(rows.get('rustfmt')!.log);
  const measured=readMeasuredRun(run,summary.identities.commit,['format','rustfmt','records'],{status,signal:null});
  assert.equal(measured.verdict,'held',output);
  assert.equal(measured.reason,reason,output);
  assert.deepEqual(measured.steps,{format:'FAIL',rustfmt:'FAIL',records:'HELD'});
});

test('only an OOM kill without a cgroup limit is a host-state hold',()=>{
  const service={result:'oom-kill',code:2,status:9};
  const actual={status:1,signal:null,stdout:'green\n',stderr:'',terminal:{
    activeState:'failed',subState:'failed',invocation:'owned',cpu:{kind:'accounted' as const,cpuUsec:1},service,
  }};
  const machine={oom:0,own_oom:0,oom_kill:1};
  assert.throws(()=>fixtureUnitOutput('fixture.service',actual,()=>killCause(machine,[0],[0])),
    (error:unknown)=>error instanceof HostStateError&&
      /fixture unit fixture.service: oom-kill \(ExecMainCode=2, ExecMainStatus=9\)\nthe machine OOM killer/.test(error.message));
  assert.throws(()=>fixtureUnitOutput('fixture.service',actual,()=>killCause(machine,[0],[1])),
    {name:'Error',message:/memory limit \(ancestor\)/});
  const own={...machine,oom:1,own_oom:1};
  assert.throws(()=>fixtureUnitOutput('fixture.service',actual,()=>killCause(own,[0],[0])),
    {name:'Error',message:/fixture unit .*: oom-kill \(ExecMainCode=2, ExecMainStatus=9\)\nfixture killed at a cgroup memory limit \(own\)/});
});

const transientWrite=`fs.writeFileSync(root+'/tooling/transient','');fs.rmSync(root+'/tooling/transient');`;
test('a file made and removed again still fails the step, through its directory',t=>{
  const {status,output,step}=gateRun(t,'tree-transient',transientWrite);
  assert.equal(status,1,output);
  assert.equal(step.verdict,'FAIL',output);
  assert.match(step.reason,/changed the membership of tooling\//);
});

test('a runner killed after a red summary fails by the service result',t=>{
  assert.throws(()=>gateRun(t,'tree-killed-after-red',transientWrite,{killAfterSummary:true}),
    {name:'Error',message:/fixture unit nts-1359-tree-writes-tree-killed-after-red-.*\.service: signal \(ExecMainCode=2, ExecMainStatus=9\)/});
});

test('a write with a preserved old mtime is held against every step that ran, never pinned on one',t=>{
  const {status,output,step,summary}=gateRun(t,'tree-preserved',`fs.writeFileSync(root+'/copied','');fs.utimesSync(root+'/copied',new Date('2001-01-01'),new Date('2001-01-01'));`);
  assert.equal(status,1,output);
  // The root directory's own mtime is real and inside the step's window: its
  // membership change is the step's. The file's preserved time proves nothing.
  assert.equal(step.verdict,'FAIL',output);
  assert.match(step.reason,/^wrote inside the checked tree: changed the membership of \.\/ and 1 more$/);
  assert.deepEqual(step.tree_writes!.map(w=>[w.path,w.candidates??null]),[['.',null],['copied',['rustfmt']]]);
  assert.deepEqual(summary.tree_writes.shared.map((w:{path:string;candidates:string[]})=>[w.path,w.candidates]),[['copied',['rustfmt']]]);
  assert.match(output,/tree write: created copied inside the checked tree at 2001-01-01T00:00:00.000Z; written by one of: rustfmt/);
});

// The staged gate reads tracked records under results/. Give these writes
// their own directory so the fixture controls which ancestors are new.
test('a write a known writer covers is reported with its issue and passes the step',t=>{
  const {status,output,step,summary}=gateRun(t,'tree-known',`fs.mkdirSync(root+'/fixture-writes/suite',{recursive:true});fs.writeFileSync(root+'/fixture-writes/suite/corpus.md','page');`,
    {known:[{issue:4242,steps:['rustfmt'],paths:['fixture-writes/suite/corpus.md']}]});
  assert.equal(status,0,output);
  assert.equal(step.verdict,'PASS',output);
  assert.ok(summary.tree_writes.known.some((w:{path:string;issue:number})=>w.path==='fixture-writes/suite/corpus.md'&&w.issue===4242),JSON.stringify(summary.tree_writes));
  assert.deepEqual(summary.tree_writes.shared,[]);
  assert.match(output,/tree write, known \(#4242\): \d+ writes? inside the checked tree, such as fixture-writes\/suite\/corpus\.md/);
  assert.equal(summary.verdict,'green');
});

test('an excepted step still fails by name for a write its entry does not cover',t=>{
  const {status,output,step,summary}=gateRun(t,'tree-known-and-not',`fs.mkdirSync(root+'/fixture-writes/suite',{recursive:true});fs.writeFileSync(root+'/fixture-writes/suite/corpus.md','page');fs.writeFileSync(root+'/fixture-writes/suite/other.md','stray');`,
    {known:[{issue:4242,steps:['rustfmt'],paths:['fixture-writes/suite/corpus.md']}]});
  assert.equal(status,1,output);
  assert.equal(step.verdict,'FAIL',output);
  // The stray file, and the directories it keeps from being the known writer's alone.
  assert.match(step.reason,/wrote inside the checked tree: created fixture-writes and 3 more/);
  assert.deepEqual(step.tree_writes!.map(w=>w.path).sort(),['.','fixture-writes','fixture-writes/suite','fixture-writes/suite/other.md']);
  assert.ok(summary.tree_writes.known.some((w:{path:string})=>w.path==='fixture-writes/suite/corpus.md'),JSON.stringify(summary.tree_writes));
  assert.equal(summary.verdict,'red');
});

test('a write while two steps run fails both, each naming the other, and the landing and the full check read red',t=>{
  // rustfmt writes while format is known to run; format ends only after the write.
  const {status,output,rows,summary}=gateRun(t,'tree-overlap',`
if(step==='format'){fs.writeFileSync(run+'/format-started','');await until(run+'/written');}
else{await until(run+'/format-started');fs.mkdirSync(root+'/.nts');fs.writeFileSync(root+'/.nts/deps.lock','lock');fs.writeFileSync(run+'/written','');}`,
    {steps:'rustfmt format'});
  assert.equal(status,1,output);
  const shared=paths(summary.tree_writes.shared);
  assert.ok(shared.includes('.nts/deps.lock'),JSON.stringify(summary.tree_writes));
  for(const [name,other] of [['rustfmt','format'],['format','rustfmt']] as const){
    const row=rows.get(name)!;
    assert.equal(row.verdict,'FAIL',output);
    assert.match(row.reason,new RegExp(`^wrote inside the checked tree, or one of ${other} did: `),row.reason);
    assert.ok(row.tree_writes!.some(w=>w.path==='.nts/deps.lock'&&w.candidates!.join()==='format,rustfmt'),JSON.stringify(row.tree_writes));
    assert.match(readFileSync(row.log,'utf8'),/tree write: created \.nts\/deps\.lock inside the checked tree at .*; written by one of: format, rustfmt/);
  }
  assert.deepEqual(consumers(summary),{full:'red',landing:'none',failed:['format','rustfmt']});
});

test('a step that makes a directory unreadable fails by name, and the walk still sees what it writes beside it',t=>{
  let lockedRoot:string|undefined;
  t.after(()=>{if(lockedRoot)chmodSync(join(lockedRoot,'locked'),0o755);});
  const {status,output,step,summary}=gateRun(t,'tree-unreadable',`fs.mkdirSync(root+'/locked');fs.writeFileSync(root+'/locked/f','');fs.chmodSync(root+'/locked',0o000);fs.writeFileSync(root+'/beside','');`,
    {before:root=>{lockedRoot=root;}});
  chmodSync(join(lockedRoot!,'locked'),0o755);
  assert.equal(status,1,output);
  assert.equal(step.verdict,'FAIL',output);
  assert.deepEqual(step.tree_writes!.map(w=>[w.change,w.path]).sort(),[['created','beside'],['modified','.'],['unreadable','locked']]);
  assert.match(readFileSync(step.log,'utf8'),/tree write: made locked unreadable \(EACCES/);
  assert.equal(summary.tree_writes.failure,null);
  assert.deepEqual(consumers(summary).full,'red');
});

test('an entry unreadable before the first step holds the passing step, by name',t=>{
  let lockedRoot:string|undefined;
  t.after(()=>{if(lockedRoot)chmodSync(join(lockedRoot,'locked'),0o755);});
  const {status,output,step,summary}=gateRun(t,'tree-unaudited','',{before:root=>{lockedRoot=root;mkdirSync(join(root,'locked'));chmodSync(join(root,'locked'),0o000);}});
  chmodSync(join(lockedRoot!,'locked'),0o755);
  assert.equal(status,1,output);
  assert.equal(step.verdict,'INSTRUMENT',output);
  assert.equal(step.instrument?.kind,'tree-audit');
  // The runner's own kind: no policy retries it, so a landing holds it.
  assert.equal(instrumentPolicy(step.instrument.kind),undefined);
  assert.match(step.reason,/^tree audit: the tree audit cannot read locked \(EACCES.*\) before the first step$/);
  assert.match(summary.tree_writes.failure,/cannot read locked/);
  assert.deepEqual(consumers(summary),{full:'held',landing:'none',failed:[]});
});

function runSlotHandoff(t:import('node:test').TestContext,first:FirstDrain){
  const other=first==='rustfmt'?'format':'rustfmt';
  const releaseOther=first==='rustfmt'?'records-ready':'late-written';
  const result=gateRun(t,'tree-slot-handoff-'+first,`
if(step==='records') {
  fs.writeFileSync(run+'/records-ready','');
  await until(run+'/write-ready');
  const stamp=Number(fs.readFileSync(run+'/write-ready','utf8'));
  fs.writeFileSync(root+'/late','');
  fs.utimesSync(root+'/late',stamp,stamp);
  fs.utimesSync(root,stamp,stamp);
  fs.writeFileSync(run+'/late-written','');
} else {
  fs.writeFileSync(run+'/'+step+'-ready','');
  await until(run+'/'+(step===${JSON.stringify(first)}?${JSON.stringify(other+'-ready')}:${JSON.stringify(releaseOther)}));
}`,
    {steps:'rustfmt format records',slotHandoff:first});
  assert.equal(result.status,1,result.output);
  assert.match(result.output,/gate: 3 step\(s\), 1 slots/);
  assert.equal(result.summary.tree_writes.failure,null,result.output);
  return result;
}

test('a step\'s freed slot starts the next step while its listing runs, and that step\'s write is its own',t=>{
  const {output,rows,summary}=runSlotHandoff(t,'rustfmt');
  assert.deepEqual(consumers(summary),{full:'red',landing:'none',failed:['records']},output);
  assert.deepEqual(summary.tree_writes.shared,[],output);
  assert.deepEqual(rows.get('records')?.tree_writes?.map(w=>[w.path,w.candidates]),[['late',undefined],['.',undefined]],output);
});

test('a rider finishes first, and a records write while rustfmt runs is shared',t=>{
  const {output,rows,summary}=runSlotHandoff(t,'format');
  assert.deepEqual(consumers(summary),{full:'red',landing:'none',failed:['records','rustfmt']},output);
  const candidates=['records','rustfmt'];
  const writes=[['late',candidates],['.',candidates]];
  assert.deepEqual(summary.tree_writes.shared.map((w:{path:string;candidates:string[]})=>[w.path,w.candidates]),writes,output);
  for(const name of candidates)assert.deepEqual(rows.get(name)?.tree_writes?.map(w=>[w.path,w.candidates]),writes,output);
  assert.match(output,/tree write: created late .*; written by one of: records, rustfmt/);
});
