import {testEnvironment} from '../gate/test-environment.ts';
// The hourly sweep's legacy gate-pin kind (legacy-gate-bin.ts): the
// pre-#907 copies in nts-gate/bin go only when verified contains the move
// and no pre-#907 gate is alive, both read again before each removal;
// nts-gate/bin-v2 is never touched.
//
//   node --test tooling/full-check/legacy-gate-bin.test.ts
import {test,type TestContext} from 'node:test';
import assert from 'node:assert/strict';
import {spawn} from 'node:child_process';
import {once} from 'node:events';
import {chmodSync,existsSync,mkdirSync,readdirSync,realpathSync,rmSync,symlinkSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {count,sweep,type CountInput} from './count.ts';
import {goneFact,runnerHistory,verifiedFact,type Fact,type LegacyGateFacts} from './legacy-gate-bin.ts';
import {scratchRepo} from '../landing/scratch-repo.ts';
import {testScratch} from '../gate/test-scratch.ts';
import {treeProcessFixture} from '../landing/tree-users-fixture.ts';
import {observeExecutables} from '../landing/tree-users.ts';

// As the real runner does, it moves to its tree's root as it starts.
const RUNNER='process.chdir(new URL("../..",import.meta.url).pathname);process.stdin.resume();process.stdout.write("ready\\n");process.stdin.on("end",()=>process.exit(0));\n';
const hex=(n:number)=>n.toString(16).padStart(64,'0');

function fixture(t:TestContext){
  const repo=scratchRepo(t,'legacy-gate-bin');
  const old=repo.commit({'tooling/gate/run.mjs':'// writes nts-gate/bin\n'+RUNNER},'before the move');
  const move=repo.commit({'tooling/gate/run.mjs':'// writes nts-gate/bin-v2\n'+RUNNER},'the move');
  const cache=realpathSync(testScratch(t,'legacy-gate-bin-cache'));
  const bin=join(cache,'nts-gate/bin'),v2=join(cache,'nts-gate/bin-v2');
  const legacy=[1,2,3].map(n=>{const dir=join(bin,hex(n));mkdirSync(dir,{recursive:true});writeFileSync(join(dir,'nts'),'legacy compiler '+n);return dir;});
  const leased=join(v2,hex(9));mkdirSync(leased,{recursive:true});writeFileSync(join(leased,'nts'),'leased compiler');
  const pids:number[]=[];
  const children:{end():Promise<void>}[]=[];
  t.after(async()=>{for(const child of children)await child.end();});
  /** A node process running `tree`'s run.mjs from `tree`, until the test ends. */
  const runner=async(tree:string,from=tree,script=join(tree,'tooling/gate/run.mjs'))=>{
    const child=spawn(process.execPath,[script],{env:testEnvironment(),cwd:from,stdio:['pipe','pipe','ignore']});
    await once(child.stdout,'data');
    pids.push(child.pid!);
    const end=async()=>{if(child.exitCode===null){child.stdin.end();await once(child,'exit');}};
    children.push({end});return {pid:child.pid!,end};
  };
  /** A process with its working directory in `dir`, until the test ends. */
  const resident=async(dir:string)=>{
    const child=spawn('cat',[],{env:testEnvironment(),cwd:dir,stdio:['pipe','ignore','ignore']});
    await once(child,'spawn');pids.push(child.pid!);
    children.push({end:async()=>{if(child.exitCode===null){child.stdin.end();await once(child,'exit');}}});
    return child.pid!;
  };
  /** A copy of `sha`'s run.mjs outside any git tree, as a fixture or a staged module closure runs one. */
  const copy=(sha:string)=>{
    const dir=join(cache,'copy-'+sha.slice(0,8));mkdirSync(join(dir,'tooling/gate'),{recursive:true});
    writeFileSync(join(dir,'tooling/gate/run.mjs'),repo.git(['show',sha+':tooling/gate/run.mjs'])+'\n');return dir;
  };
  const checkout=(sha:string,dir=join(repo.dir,'checkout-'+sha.slice(0,8)))=>{repo.git(['worktree','add','-q','--detach',dir,sha]);return realpathSync(dir);};
  const verified=(sha:string)=>repo.git(['branch','-f','verified',sha]);
  // Runners' files were written just before they started. The supplied boot
  // time, the kernel's own plus `later`, places each start that much after
  // its file, as a long-running gate's is; no case reads a wall clock.
  const boot=observeExecutables('node',{pids:[]}).bootWallMs;
  const facts=(later=60_000):LegacyGateFacts=>({
    verified:()=>verifiedFact(repo.root,{move}),
    gone:()=>goneFact(bin,{pids,move,history:runnerHistory(repo.root,{move}),bootWallMs:boot+later}),
  });
  const counted=(legacyGateBin:LegacyGateFacts|undefined)=>count({plan:'',local:[],remote:[],pulls:[],issues:[],recordCitations:[],worktrees:[],
    shared:cache,cache,root:cache,main:null,verified:null,slices:[],activeUnits:[],now:0,...(legacyGateBin?{legacyGateBin}:{})} satisfies CountInput,
    {'nts-gate':{kind:'kept',why:'fixture'}});
  return {repo,old,move,cache,bin,v2,legacy,leased,runner,resident,copy,checkout,verified,facts,counted};
}
const named=(lines:readonly string[]|undefined,pattern:RegExp)=>(lines??[]).filter(line=>pattern.test(line));

test('with verified past the move and only post-move gates alive, the sweep removes every legacy pin and nothing in bin-v2',async t=>{
  const f=fixture(t);f.verified(f.move);
  await f.runner(f.checkout(f.move));
  const result=f.counted(f.facts());
  assert.deepEqual(result.removable.map(one=>one.path),f.legacy);
  assert.equal(result.verdict,'PASS');
  assert.equal(named(result.notices,/the sweep removes it/).length,3,JSON.stringify(result.notices));
  const lines=sweep(result.removable,f.cache);
  for(const [index,line] of lines.entries())assert.match(line,new RegExp(
    `^swept ~/\\.cache/nts-gate/bin/${hex(index+1)} \\(\\d+\\.\\d MiB\\): legacy gate pin from before #907; at removal: `+
    `verified ${f.move.slice(0,12)} contains #907's move ${f.move.slice(0,12)}; no pre-#907 run\\.mjs alive \\(1 post-#907 runner checked\\) and no process uses the legacy root$`));
  for(const dir of f.legacy)assert.equal(existsSync(dir),false);
  assert.deepEqual(readdirSync(f.v2),[hex(9)],'bin-v2 is untouched');
  assert.equal(existsSync(join(f.leased,'nts')),true);
  const again=f.counted(f.facts());
  assert.deepEqual(named(again.notices,/nts-gate\/bin\//),[],'the count stops naming them');
  assert.deepEqual(again.removable,[]);
});

test('a live pre-move gate keeps every legacy pin before it opens anything under bin, and the count says why',async t=>{
  const f=fixture(t);f.verified(f.move);
  const old=await f.runner(f.checkout(f.old));
  const result=f.counted(f.facts());
  assert.deepEqual(result.removable,[]);
  assert.match(named(result.notices,/legacy gate pin\(s\) kept/).join('\n'),new RegExp(`^~/\\.cache/nts-gate/bin: 3 legacy gate pin\\(s\\) kept: pid ${old.pid} runs a pre-#907 run\\.mjs in \\S+: its run\\.mjs is a version from before #907's move`));
  assert.equal(named(result.notices,/kept while a pre-#907 gate may use it/).length,3);
  for(const dir of f.legacy)assert.equal(existsSync(dir),true);
  assert.deepEqual(readdirSync(f.v2),[hex(9)]);
  await old.end();
  assert.equal(f.counted(f.facts()).removable.length,3,'once it ends, the pins are free');
});

test('verified before the move keeps every legacy pin, and the count says why',t=>{
  const f=fixture(t);f.verified(f.old);
  const result=f.counted(f.facts());
  assert.deepEqual(result.removable,[]);
  assert.deepEqual(named(result.notices,/legacy gate pin\(s\) kept/),[`~/.cache/nts-gate/bin: 3 legacy gate pin(s) kept: verified ${f.old.slice(0,12)} predates #907's move ${f.move.slice(0,12)}`]);
  assert.equal(sweep(result.removable,f.cache).length,0);
  for(const dir of f.legacy)assert.equal(existsSync(dir),true);
  assert.deepEqual(readdirSync(f.v2),[hex(9)]);
});

test('a process using the legacy root keeps it, whoever started it',async t=>{
  const f=fixture(t);f.verified(f.move);
  const pid=await f.resident(f.legacy[1]!);
  const result=f.counted(f.facts());
  assert.deepEqual(result.removable,[]);
  assert.match(named(result.notices,/kept:/).join('\n'),new RegExp(`pid ${pid} cat \\(its working directory\\) uses the legacy root`));
});

test('a post-move tree whose run.mjs changed after its gate started is not proved and keeps the pins',async t=>{
  const f=fixture(t);f.verified(f.move);
  const tree=f.checkout(f.move),gate=await f.runner(tree);
  // The same bytes again: the tree reads clean, but the process may have loaded something else.
  writeFileSync(join(tree,'tooling/gate/run.mjs'),'// writes nts-gate/bin-v2\n'+RUNNER);
  const result=f.counted(f.facts(0));
  assert.deepEqual(result.removable,[]);
  assert.match(named(result.notices,/kept:/).join('\n'),new RegExp(`pid ${gate.pid} runs a pre-#907 run\\.mjs in \\S+: its \\S+run\\.mjs changed after it started`));
});

test('a linked candidate is kept and named, and its target in bin-v2 survives the sweep',t=>{
  const f=fixture(t);f.verified(f.move);
  symlinkSync(f.leased,join(f.bin,hex(7)));
  const result=f.counted(f.facts());
  assert.deepEqual(result.removable.map(one=>one.path),f.legacy);
  assert.deepEqual(named(result.notices,/legacy gate pin kept/),[`~/.cache/nts-gate/bin/${hex(7)}: legacy gate pin kept: not a real folder`]);
  sweep(result.removable,f.cache);
  assert.equal(existsSync(join(f.leased,'nts')),true);
  assert.deepEqual(readdirSync(f.v2),[hex(9)]);
});

test('a legacy root reached through a link keeps every candidate',t=>{
  const f=fixture(t);f.verified(f.move);
  const elsewhere=join(f.cache,'elsewhere');
  mkdirSync(join(elsewhere,hex(5)),{recursive:true});
  const linked=join(f.cache,'linked');mkdirSync(join(linked,'nts-gate'),{recursive:true});symlinkSync(elsewhere,join(linked,'nts-gate/bin'));
  const result=count({plan:'',local:[],remote:[],pulls:[],issues:[],recordCitations:[],worktrees:[],shared:linked,cache:linked,root:linked,
    main:null,verified:null,slices:[],activeUnits:[],now:0,legacyGateBin:f.facts()},{'nts-gate':{kind:'kept',why:'fixture'}});
  assert.deepEqual(result.removable,[]);
  assert.match(named(result.notices,/legacy gate pin kept/).join('\n'),/reached through a link/);
  assert.equal(existsSync(join(elsewhere,hex(5))),true);
});

test('facts that stop holding between the count and the removal keep the folder',t=>{
  const f=fixture(t);
  let alive=false;
  const facts:LegacyGateFacts={verified:()=>({holds:true,observed:'verified fixture'}),
    gone:():Fact=>alive?{holds:false,why:'pid 4242 runs a pre-#907 run.mjs'}:{holds:true,observed:'no gate'}};
  const result=f.counted(facts);
  assert.equal(result.removable.length,3);
  alive=true;
  assert.deepEqual(sweep(result.removable,f.cache),f.legacy.map((_,index)=>`kept ~/.cache/nts-gate/bin/${hex(index+1)}: pid 4242 runs a pre-#907 run.mjs`));
  for(const dir of f.legacy)assert.equal(existsSync(dir),true);
});

test('unobserved owners keep the legacy pins',t=>{
  const f=fixture(t);
  const result=f.counted(undefined);
  assert.deepEqual(result.removable,[]);
  assert.deepEqual(named(result.notices,/legacy gate pin\(s\) kept/),['~/.cache/nts-gate/bin: 3 legacy gate pin(s) kept: its owners were not observed']);
});

test('a node process that cannot be read inside an nts cgroup keeps the legacy pins',t=>{
  const f=fixture(t);f.verified(f.move);
  const p=treeProcessFixture(t);
  writeFileSync(join(p.proc,'stat'),'btime 1000\n');
  rmSync(join(p.task,'exe'));symlinkSync('/opt/node/bin/node',join(p.task,'exe'));
  writeFileSync(join(p.task,'cmdline'),'node\0tooling/gate/run.mjs\0');chmodSync(join(p.task,'cmdline'),0);
  const facts:LegacyGateFacts={verified:()=>verifiedFact(f.repo.root,{move:f.move}),gone:()=>goneFact(f.bin,{proc:p.proc,move:f.move,ticksPerSecond:100})};
  const result=f.counted(facts);
  assert.deepEqual(result.removable,[]);
  assert.match(named(result.notices,/legacy gate pin\(s\) kept/).join('\n'),/kept: unreadable process 42: .*EACCES/);
});

test('a copy of a run.mjs version main held after the move is proved by its bytes, one from before is not',async t=>{
  const f=fixture(t);f.verified(f.move);
  const current=await f.runner(f.copy(f.move));
  assert.equal(f.counted(f.facts()).removable.length,3,'a copy of a post-move version is no old gate');
  const old=await f.runner(f.copy(f.old));
  const result=f.counted(f.facts());
  assert.deepEqual(result.removable,[]);
  const why=named(result.notices,/legacy gate pin\(s\) kept/).join('\n');
  assert.match(why,new RegExp(`pid ${old.pid} runs a pre-#907 run\\.mjs in \\S+: its run\\.mjs is a version from before #907's move`));
  assert.doesNotMatch(why,new RegExp(`pid ${current.pid} `));
});

test('a task tree past the move with its own committed run.mjs is proved by its HEAD; uncommitted edits are not',async t=>{
  const f=fixture(t);f.verified(f.move);
  const tree=f.checkout(f.move);
  f.repo.commit({'tooling/gate/run.mjs':'// a task changes the runner\n'+RUNNER},'a task',tree);
  const task=await f.runner(tree);
  assert.equal(f.counted(f.facts()).removable.length,3,'its HEAD contains the move and its run.mjs is clean');
  await task.end();
  writeFileSync(join(tree,'tooling/gate/run.mjs'),'// an uncommitted edit\n'+RUNNER);
  const edited=await f.runner(tree);
  assert.match(named(f.counted(f.facts()).notices,/kept:/).join('\n'),new RegExp(`pid ${edited.pid} runs a pre-#907 run\\.mjs in \\S+: its run\\.mjs differs from its tree's HEAD`));
  await edited.end();
  const older=f.checkout(f.old);
  f.repo.commit({'tooling/gate/run.mjs':'// a task from before the move\n'+RUNNER},'an old task',older);
  const stale=await f.runner(older);
  assert.match(named(f.counted(f.facts()).notices,/kept:/).join('\n'),new RegExp(`pid ${stale.pid} runs a pre-#907 run\\.mjs in \\S+: its tree's HEAD predates #907's move`));
});

test('a gate started by a relative path is unproved, since run.mjs leaves the directory it started in',async t=>{
  const f=fixture(t);f.verified(f.move);
  const tree=f.checkout(f.old),gate=await f.runner(tree,join(tree,'tooling/gate'),'run.mjs');
  const result=f.counted(f.facts());
  assert.deepEqual(result.removable,[]);
  assert.deepEqual(named(result.notices,/kept:/),[`~/.cache/nts-gate/bin: 3 legacy gate pin(s) kept: pid ${gate.pid} runs an unproved run.mjs (cwd ${tree}): it was started by the relative path run.mjs, from an unknown directory`]);
});

test('a gate started through a link is unproved',async t=>{
  const f=fixture(t);f.verified(f.move);
  const tree=f.checkout(f.move),link=join(f.cache,'linked-tree');symlinkSync(tree,link);
  const gate=await f.runner(tree,tree,join(link,'tooling/gate/run.mjs'));
  const result=f.counted(f.facts());
  assert.deepEqual(result.removable,[]);
  assert.deepEqual(named(result.notices,/kept:/),[`~/.cache/nts-gate/bin: 3 legacy gate pin(s) kept: pid ${gate.pid} runs an unproved run.mjs (cwd ${tree}): its ${join(link,'tooling/gate/run.mjs')} is reached through a link (now ${join(tree,'tooling/gate/run.mjs')})`]);
});

for(const change of ['removed','retargeted'] as const)test(`a gate started through a link not named for a gate runner is unproved once that link is ${change}`,async t=>{
  const f=fixture(t);f.verified(f.move);
  // The link's own name says nothing: only what it named when the process started matters.
  const old=f.checkout(f.old),link=join(f.cache,'g');symlinkSync(join(old,'tooling/gate'),link);
  const gate=await f.runner(old,old,join(link,'run.mjs'));
  rmSync(link);
  let why:string;
  if(change==='removed')why=`its ${join(link,'run.mjs')} is gone: ENOENT`;
  else{
    const other=join(f.cache,'conformance');mkdirSync(other);writeFileSync(join(other,'run.mjs'),'// another tool\n');symlinkSync(other,link);
    why=`its ${join(link,'run.mjs')} is reached through a link (now ${join(other,'run.mjs')})`;
  }
  const result=f.counted(f.facts());
  assert.deepEqual(result.removable,[]);
  const lines=named(result.notices,/kept:/);
  assert.equal(lines.length,1,JSON.stringify(lines));
  assert.ok(lines[0]!.startsWith(`~/.cache/nts-gate/bin: 3 legacy gate pin(s) kept: pid ${gate.pid} runs an unproved run.mjs (cwd ${old}): ${why}`),lines[0]!);
});

test('a path not in normal form is unproved: the kernel and the runtime may read it as different files',async t=>{
  const f=fixture(t);f.verified(f.move);
  // Through the kernel the typed path reaches the pre-move tree's file
  // (the link first, then its ..); with its .. dropped as text, as node
  // resolves a main module, it names the post-move tree's. The guard proves
  // neither, whichever the runtime loads.
  const base=join(f.cache,'paths'),hop=join(base,'b','c');
  mkdirSync(hop,{recursive:true});
  f.checkout(f.move,join(base,'t'));symlinkSync(f.checkout(f.old),join(base,'b','t'));symlinkSync(hop,join(base,'link'));
  const typed=join(base,'link')+'/../t/tooling/gate/run.mjs';
  assert.equal(realpathSync.native(typed),realpathSync(join(base,'b','t','tooling/gate/run.mjs')),'the kernel reaches the pre-move file');
  assert.equal(realpathSync(typed),realpathSync(join(base,'t','tooling/gate/run.mjs')),'the text\'s normal form names the post-move file');
  const gate=await f.runner(base,base,typed);
  const result=f.counted(f.facts());
  assert.deepEqual(result.removable,[]);
  const cwd=realpathSync(join(base,'t'));
  assert.deepEqual(named(result.notices,/kept:/),[`~/.cache/nts-gate/bin: 3 legacy gate pin(s) kept: pid ${gate.pid} runs an unproved run.mjs (cwd ${cwd}): it was started by the path ${typed}, which is not in normal form`]);
});
