import { test as nodeTest, type TestContext } from "node:test";
import assert from "node:assert/strict";
import { AsyncLocalStorage } from "node:async_hooks";
import * as fs from "node:fs";
import { join } from "node:path";
import { assertStateVersion } from "../gate/state-version.ts";
import { DISK_TRASH } from "../gate/disk-reclamation.ts";
import { hostObservations } from "../gate/host-observations.ts";
import { ownMemory } from "../gate/test-memory.ts";
import { advanceMain } from "./git.ts";
import { describePool, IDLE_LIMIT_MS, OPERATION_WAIT_MS, Pool, type PoolTree, PoolFull, PoolRetry, poolExit, pruneLines, registeredRunTrees, TreeInUse, reportPoolStatus, statusJson, WARM_MINIMUM } from "./pool.ts";
import { observedPool, observedProcess, GB, DAY, FLOOR, NOW, type ObservedPool } from "./pool-observations-fixture.ts";
import { workerPresence as readPresence, workerPresenceFile } from "./pool-presence.ts";
import { TreePin } from "./tree-pin.ts";
import { treeUsers, describeUsers, TreeOwned, TreeOwnershipUnavailable, type TreeProcessOptions, type TreeUser } from "./tree-users.ts";
import { missingCall } from "./run-observations-fixture.ts";
import { scratchRepo } from "./scratch-repo.ts";
import { issueOfBranch } from "../tasks/branch.ts";

// Every case owns the same observation for the pool and the test's setup/assertions.
const caseScope = new AsyncLocalStorage<{pool?:ObservedPool}>();
const test = (title:string,body:(t:TestContext)=>void|Promise<void>) => nodeTest(title,t=>caseScope.run({},()=>body(t)));
const pool = (_t:TestContext,size=2,options:Parameters<typeof observedPool>[1]={}) => {
  const result=observedPool(size,options);
  caseScope.getStore()!.pool=result;
  return result;
};
const fixture=()=>caseScope.getStore()!.pool!;
const existsSync=(path:string)=>fixture().files.existsSync(path);
const mkdirSync=(...args:Parameters<ObservedPool["files"]["mkdirSync"]>)=>fixture().files.mkdirSync(...args);
const rmSync=(...args:Parameters<ObservedPool["files"]["rmSync"]>)=>fixture().files.rmSync(...args);
const writeFileSync=(path:string,text:string)=>fixture().files.writeFileSync(path,text);
const readFileSync=(path:string,encoding:"utf8")=>fixture().files.readFileSync(path,encoding);
const lstatSync=(path:string)=>fixture().files.lstatSync(path), statSync=lstatSync;
const chmodSync=(path:string,mode:number)=>fixture().files.chmodSync(path,mode);
const completeBuild=(tree:string,name:string,output:string)=>fixture().completeBuild(tree,name,output);
const workerPresence=(tree:string,branch:string)=>{
  const {files}=fixture();
  return readPresence(tree,branch,{uid:()=>1000,stat:files.lstatSync,read:files.readFileSync,record:files.record,remove:path=>files.rmSync(path,{force:true})});
};

const names = (p: Pool) => p.trees().map(t => `${t.name} ${t.state}${t.branch ? ` ${t.branch}` : ""}`);

test("observed Git refuses the update-ref -m fast-forward and leaves refs untouched", t => {
  const { s } = pool(t, 0);
  const main = "refs/heads/main", base = s.main(), ref = "refs/heads/control";
  const tip = s.create(base, "tip", new Map(s.snapshot(base).files));
  s.checkout(s.root, base, null);
  s.git(["update-ref", ref, tip]);
  assert.equal(s.resolve(ref), tip);
  const before = new Map(s.refs);
  assert.throws(() => advanceMain(s.gitView, base, tip), {
    message: `unexpected effect: Git update-ref -m landing: fast-forward ${main} ${tip} ${base}`,
  });
  assert.deepEqual(s.refs, before);
  assert.notEqual(s.command(["update-ref", "-d", ref, base]).status, 0);
  assert.equal(s.resolve(ref), tip);
  s.git(["update-ref", "-d", ref, tip]);
  assert.equal(s.resolve(ref), undefined);
});

test('pool inventory, input linking and ownership observations do not hold the shared capacity lock',t=>{
  const f=pool(t,0);let checks=0;
  const available=()=>{const lock=f.held(join(f.p.dir,'.lock'));assert.ok(lock,'pool work leaves the shared capacity lock available');lock.close();checks++;};
  const original=f.p.capacity.host.allocatedBytes;
  f.p.capacity.host.allocatedBytes=path=>{available();return original(path);};
  const p=f.openPool(()=>available(),{host:f.p.capacity.host,users:()=>{available();return [];},reclamation:{services:[],ownership:()=>available()}});
  p.init(1);p.take('fix/outside-pool-lock');p.detach('fix/outside-pool-lock');p.attach('fix/outside-pool-lock');p.give('fix/outside-pool-lock');
  assert.ok(checks>=4);assert.equal(p.trees()[0]!.state,'free');
});

test('a refused cold take retires only its empty pinned placeholder before Git add',t=>{
  const f=pool(t,0);f.observe({freeBytes:FLOOR-1,freeInodes:1000});
  assert.throws(()=>f.p.take('pin-refusal'),PoolFull);
  const path=join(f.p.dir,'1');assert.equal(existsSync(path),false);assert.deepEqual(TreePin.users(path),[]);
  assert.deepEqual(f.p.trees(),[]);assert.equal(f.s.git(['worktree','list','--porcelain']).includes(path),false);
});

test('pin publication and empty-placeholder retirement change no capacity generation',t=>{
  const f=pool(t,0);f.observe({freeBytes:FLOOR-1,freeInodes:1000});
  const run=f.p.capacity.transactions.run.bind(f.p.capacity.transactions),seen:string[]=[];
  f.p.capacity.transactions.run=(operation,path,body,wait,options)=>{
    if(!['pool-tree-pin','pool-placeholder-retire'].includes(operation))return run(operation,path,body,wait,options);
    const before=f.p.capacity.state.read().generation;
    try{return run(operation,path,body,wait,options);}finally{assert.equal(f.p.capacity.state.read().generation,before);seen.push(operation);}
  };
  assert.throws(()=>f.p.take('review-pin-refusal'),PoolFull);assert.deepEqual(seen,['pool-tree-pin','pool-placeholder-retire']);
});

test('a failed pin observation still closes its FD and retires its empty placeholder',t=>{
  const f=pool(t,0),run=f.p.capacity.transactions.run.bind(f.p.capacity.transactions),failure=Error('missing pool pin clock observation');
  f.p.capacity.transactions.run=(operation,path,body,wait,options)=>{
    if(operation!=='pool-tree-pin')return run(operation,path,body,wait,options);
    const original=f.p.capacity.host.now;let reads=0;
    f.p.capacity.host.now=()=>{if(++reads===2)throw failure;return original();};
    try{return run(operation,path,body,wait,options);}finally{f.p.capacity.host.now=original;}
  };
  assert.throws(()=>f.p.take('failed-pin'),error=>error===failure);
  assert.equal(f.fds.size,0);
  const path=join(f.p.dir,'1');assert.equal(existsSync(path),false);assert.deepEqual(TreePin.users(path),[]);
});

test("init prewarms the missing trees, detached at main, each with its inputs", t => {
  const { s, p, linked } = pool(t, 3);
  const trees = p.trees();
  assert.deepEqual(trees.map(t => `${t.name} ${t.state}`), ["1 free", "2 free", "3 free"]);
  assert.deepEqual(linked, trees.map(t => t.path));
  const main = s.git(["rev-parse", "main"]);
  assert.ok(trees.every(t => t.head === main && t.branch === null));
  p.init(3);
  assert.equal(linked.length, 3, "a tree that exists is left as it is");
  assert.throws(() => p.init(0), /a pool of 0 trees/);
});

test("a task takes a free tree on its branch at the newest main, keeps it, and the pool grows when every tree is held", t => {
  const { s, p, linked } = pool(t);
  const newer = s.commit({ "src/a.txt": "a\n" }, "main moved");
  const one = p.take("fix/a");
  assert.equal(one.name, "1");
  assert.equal(one.branch, "fix/a");
  assert.equal(s.git(["rev-parse", "fix/a"]), newer, "the branch starts at the newest main");
  assert.ok(existsSync(join(one.path, "src/a.txt")));
  assert.equal(linked.at(-1), one.path, "its inputs are linked again");
  assert.equal(p.take("fix/a").name, "1", "asking again is the same tree");
  assert.equal(p.take("fix/b").name, "2");
  // Every tree held: a new one, past what init made.
  const three = p.take("fix/c");
  assert.equal(three.name, "3");
  assert.equal(three.path, join(p.dir, "3"));
  assert.equal(s.git(["rev-parse", "fix/c"]), newer);
  assert.ok(linked.includes(three.path), "a new tree gets its inputs");
  assert.deepEqual(names(p), ["1 held fix/a", "2 held fix/b", "3 held fix/c"]);
  assert.throws(() => p.take("main"), /not a task branch/);
  // A task's branch that already exists is checked out as it is.
  s.git(["branch", "fix/old", "main~1"]);
  p.give("fix/b");
  const old = p.take("fix/old");
  assert.equal(old.name, "2", "a free tree before a new one");
  assert.equal(old.head, s.git(["rev-parse", "main~1"]));
  assert.equal(old.behind, 1);
});

test("a free tree with a warm target is taken before a cold one", t => {
  const { p } = pool(t, 3);
  for(const name of ['nts-dev','clippy'] as const){const output=join(p.dir,'3','target',name);mkdirSync(output,{recursive:true});completeBuild(join(p.dir,'3'),name,output);}
  assert.equal(p.take("fix/a").name, "3");
  assert.equal(p.take("fix/b").name, "1");
});

test("with a folder on a second disk, a task's tree is there, and in the home only while that disk is full", t => {
  const added = { folder: "/data/pool", freeBytes: 1000 * GB }, { p } = pool(t, 2, { added });
  const paths = () => p.trees().map(tree => tree.path);
  assert.deepEqual(paths(), ["/observed-pool/pool/1", "/observed-pool/pool/2"], "free, in the home");
  assert.equal(p.take("fix/a").path, "/data/pool/101", "a new tree, before a free one in the home");
  assert.equal(p.take("fix/a").path, "/data/pool/101", "its task finds it again");
  p.give("fix/a");
  assert.equal(p.take("fix/b").path, "/data/pool/101", "a free tree there before a new one");
  assert.equal(p.take("fix/c").path, "/data/pool/102");
  added.freeBytes = FLOOR - 1;
  assert.deepEqual([p.room().ok, p.room().mount], [true, "/"]);
  assert.equal(p.take("fix/d").path, "/observed-pool/pool/1", "that disk is full");
  assert.equal(p.take("fix/b").path, "/data/pool/101", "a held tree stays its task's");
  assert.equal(p.release("fix/c", p.trees().find(tree => tree.branch === "fix/c")!.head).state, "reset");
  assert.deepEqual(names(p), ["1 held fix/d", "2 free", "101 held fix/b", "102 free"]);
});

test("a new tree goes to the disk with more room above its own floor", t => {
  const floor = (mount: string, floorBytes: number) => ({ mount, floorBytes, lowBytes: floorBytes + 12 * GB, highBytes: floorBytes + 24 * GB });
  const place = (home: number, data?: number, floors = [floor("/", 40 * GB), floor("/mnt/nts-data", 40 * GB)]) => {
    const f = pool(t, 0, { floors, ...(data === undefined ? {} : { added: { folder: "/data/pool", freeBytes: data * GB } }) });
    f.observe({ freeBytes: home * GB, freeInodes: 1000 });
    return { ...f, take: () => f.p.take("fix/a").path };
  };
  const home = "/observed-pool/pool/1", data = "/data/pool/101";
  assert.equal(place(165, 98).take(), home, "the home's disk has more");
  assert.equal(place(98, 165).take(), data, "the second disk has more");
  assert.equal(place(130, 90, [floor("/", 100 * GB), floor("/mnt/nts-data", 40 * GB)]).take(), data, "30 above a floor of 100 against 50 above one of 40");
  assert.equal(place(98).take(), home, "no second folder is named");
  const full = place(39, 38);
  assert.deepEqual([full.p.room().ok, full.p.room().mount], [false, "/"], "both are below their floors: the home's answers");
  assert.throws(full.take, PoolFull);
});

test("a free tree on the second disk is handed out before a new one on a roomier home", t => {
  const added = { folder: "/data/pool", freeBytes: 1000 * GB }, { p } = pool(t, 0, { added });
  p.take("fix/a");
  added.freeBytes = 90 * GB;
  p.give("fix/a");
  assert.deepEqual(p.prune({ now: NOW }).removed, [], "and the upkeep leaves it its time");
  assert.equal(p.take("fix/b").path, "/data/pool/101");
  assert.equal(p.take("fix/c").path, "/observed-pool/pool/1");
});

test('take --issue leaves an attached task with a detached HEAD in its own tree',async t=>{
  const f=pool(t,2),{p,s}=f,tree=p.take('1129');
  const file=workerPresenceFile(tree.path),presence=readFileSync(file,'utf8');
  s.git(['switch','-q','--detach',tree.head],tree.path);
  const taken=await poolCli(f,'take','--issue','1379');
  assert.equal(taken.status,0,taken.stderr);
  assert.equal(taken.stdout.split('\n')[0],join(p.dir,'2'));
  assert.equal(s.git(['branch','--show-current'],tree.path),'');
  assert.equal(s.git(['rev-parse','HEAD'],tree.path),tree.head);
  assert.equal(readFileSync(file,'utf8'),presence);
  const row=p.statusTrees().find(row=>row.path===tree.path)!;
  assert.equal(row.state,'held-detached');
  assert.match(describePool([row],NOW),/held-detached.*1129/);
  assert.deepEqual(JSON.parse((await poolCli(f,'status','--json')).stdout).trees.map((row:{state:string;task:string})=>[row.state,row.task]),
    [['held-detached','1129'],['held','1379']]);
  assert.equal(p.release('1129',tree.head).state,'kept');
  assert.throws(()=>p.give(tree.path),/attached worker holds its detached checkout/);
  assert.equal(readFileSync(file,'utf8'),presence);
});

test('take --issue retries while its own attached task has a detached HEAD',async t=>{
  const f=pool(t,1),{p,s}=f,tree=p.take('1129');
  const file=workerPresenceFile(tree.path),presence=readFileSync(file,'utf8');
  s.git(['switch','-q','--detach',tree.head],tree.path);
  const refused=await poolCli(f,'take','--issue','1129');
  assert.equal(refused.status,75,refused.stdout+refused.stderr);
  assert.match(refused.stderr,/1129.*HEAD is detached/);
  assert.equal(refused.stdout,'');
  assert.equal(s.git(['branch','--show-current'],tree.path),'');
  assert.equal(readFileSync(file,'utf8'),presence);
  s.git(['switch','-q','1129'],tree.path);
  assert.equal((await poolCli(f,'take','--issue','1129')).status,0);
  assert.equal(s.git(['branch','--show-current'],tree.path),'1129');
});

test('take reuses a detached checkout once its worker detaches and it has no users',t=>{
  const f=pool(t,1),{p,s}=f,tree=p.take('1129');
  s.git(['switch','-q','--detach',tree.head],tree.path);
  assert.equal(p.detach('1129').presence?.state,'detached');
  assert.equal(p.trees()[0]!.state,'free');
  assert.equal(p.take('1379').path,tree.path);
  assert.equal(workerPresence(tree.path,'1379').state,'attached');
});

test('take --issue keeps a task branch checked out during the idle process observation',async t=>{
  let switchDuringObservation:(path:string)=>void=()=>{};
  const f=pool(t,2,{users:path=>{switchDuringObservation(path);return [];}}),{p,s}=f,tree=p.take('1129');
  p.detach('1129');
  s.git(['switch','-q','--detach',tree.head],tree.path);
  const file=workerPresenceFile(tree.path),presence=readFileSync(file,'utf8');
  switchDuringObservation=path=>{
    if(path!==tree.path||!TreePin.users(path).length)return;
    switchDuringObservation=()=>{};
    s.git(['switch','-q','-c','1378'],tree.path);
  };
  const taken=await poolCli(f,'take','--issue','1379');
  assert.equal(taken.status,0,taken.stderr);
  assert.equal(taken.stdout.split('\n')[0],join(p.dir,'2'));
  assert.equal(s.git(['branch','--show-current'],tree.path),'1378');
  assert.equal(readFileSync(file,'utf8'),presence);
  assert.match(p.statusTrees()[0]!.presence!.diagnostic!,/record names 1129, tree holds 1378/);
});

test('take skips an occupied detached slot before trying its held resource lock',async t=>{
  let busy:string|undefined;
  const f=pool(t,2,{users:path=>path===busy?[{pid:42,command:'worker',where:'its working directory'}]:[]});
  const {p,s}=f,tree=p.take('1129');
  p.detach('1129');
  s.git(['switch','-q','--detach',tree.head],tree.path);
  const file=workerPresenceFile(tree.path),presence=readFileSync(file,'utf8');
  busy=tree.path;
  const lock=f.held(tree.path+'.lock');assert.ok(lock);
  try{
    assert.deepEqual(p.statusTrees().map(row=>row.state),['held-detached','free']);
    const taken=await poolCli(f,'take','--issue','1379');
    assert.equal(taken.status,0,taken.stderr);
    assert.equal(taken.stdout.split('\n')[0],join(p.dir,'2'));
    assert.equal(s.git(['branch','--show-current'],tree.path),'');
    assert.equal(readFileSync(file,'utf8'),presence);
  }finally{lock.close();}
});

for(const owner of ['pin','process'] as const)test(`take skips a detached tree with a live ${owner} discovered at revalidation`,t=>{
  const f=pool(t,2),{p,s}=f,tree=p.take('1129');
  p.detach('1129');
  s.git(['switch','-q','--detach',tree.head],tree.path);
  const file=workerPresenceFile(tree.path),presence=readFileSync(file,'utf8');
  let busy=false,pin:TreePin|undefined;
  const contender=f.openPool(()=>{},{users:path=>busy&&path===tree.path?[{pid:42,command:'worker',where:'its working directory'}]:[]});
  const open=f.effects.pin;
  const inject=t.mock.method(f.effects,'pin',(path:string,create?:boolean)=>{
    if(path===tree.path){
      assert.equal(create,true);
      if(owner==='pin')pin=open(path);else busy=true;
    }
    return open(path,create);
  });
  try{
    assert.equal(contender.take('1379').name,'2');
    assert.equal(contender.statusTrees()[0]!.state,'held-detached');
    assert.equal(s.git(['branch','--show-current'],tree.path),'');
    assert.equal(readFileSync(file,'utf8'),presence);
  }finally{inject.mock.restore();pin?.close();}
  busy=false;
  assert.equal(contender.take('1380').path,tree.path);
});

test('attach, detach and take own worker presence while status stays read-only',t=>{
  const {p}=pool(t,1),tree=p.take('884'),file=workerPresenceFile(tree.path);
  assert.equal(workerPresence(tree.path,'884').state,'attached');
  p.detach('884');const bytes=readFileSync(file,'utf8');
  assert.equal(JSON.parse(bytes).version,1,'presence is written in the shape every reader parses');
  const trees=p.measured(p.statusTrees()),status=statusJson(p.dir,trees,p.room(),NOW);
  assert.equal(status.version,2);assert.equal(status.trees[0]!.worker_presence,'detached');
  assert.equal(readFileSync(file,'utf8'),bytes,'status never attaches a worker');
  p.attach('884');assert.equal(workerPresence(tree.path,'884').state,'attached');
  p.detach('884');assert.equal(p.take('884').path,tree.path);assert.equal(workerPresence(tree.path,'884').state,'attached');
  assert.throws(()=>p.detach('absent'),/no pool tree holds/);
  for(const body of [null,'{broken',JSON.stringify({version:99})]){
    if(body===null)rmSync(file);else writeFileSync(file,body);
    const status=statusJson(p.dir,p.measured(p.statusTrees()),p.room(),NOW);
    assert.equal(status.trees[0]!.worker_presence,body===null?'attached':'unknown');
    if(body===null){assert.equal(status.trees[0]!.presence_diagnostic,null);assert.equal(existsSync(file),false);}
    else{assert.match(status.trees[0]!.presence_diagnostic!,/worker.json/);assert.equal(readFileSync(file,'utf8'),body);}
  }
  assert.throws(()=>p.attach('884'),/unsupported future state version/);
});

test('the CLI attach/detach verbs and take --issue preserve the branch and status v2 bytes',async t=>{
  const f=pool(t,1),{p,s}=f,tree=p.take('884');
  const cli=async (...args:string[])=>{
    const result=await poolCli(f,...args);
    assert.equal(result.status,0,result.stdout+result.stderr);return result.stdout;
  };
  assert.match(await cli('detach','884'),/task 884: detached/);
  const before=readFileSync(workerPresenceFile(tree.path),'utf8');
  const status=JSON.parse(await cli('status','--json','--details'));assert.equal(status.version,2);assert.equal(status.trees[0].worker_presence,'detached');
  assert.equal(readFileSync(workerPresenceFile(tree.path),'utf8'),before);
  assert.match(await cli('attach','884'),/task 884: attached/);
  await cli('detach','884');await cli('take','--issue','884');
  assert.equal(workerPresence(tree.path,'884').state,'attached');assert.equal(s.git(['branch','--show-current'],tree.path),'884');
  for(const command of ['systemctl','busctl'])
    assert.throws(()=>missingCall('unsupplied '+command+' request: unsupplied-observation'),new RegExp('unsupplied '+command+' request.*unsupplied-observation'));
});

for(const action of ['take','attach'] as const)test('an attached hold stays accessible below the floor, unchanged: '+action,t=>{
  const {p,s,observe}=pool(t,1),tree=p.take('884');
  writeFileSync(join(tree.path,'notes.txt'),'uncommitted task work');
  observe({freeBytes:FLOOR-1,freeInodes:1000});
  const record=readFileSync(workerPresenceFile(tree.path),'utf8'),inode=lstatSync(workerPresenceFile(tree.path)).ino,changes=s.git(['status','--porcelain'],tree.path);
  const resumed=p[action]('884');
  assert.equal(resumed.path,tree.path);assert.equal(resumed.head,tree.head);assert.equal(resumed.presence!.state,'attached');
  assert.equal(readFileSync(workerPresenceFile(tree.path),'utf8'),record);
  assert.equal(lstatSync(workerPresenceFile(tree.path)).ino,inode,'idempotent access publishes no replacement record');
  assert.equal(s.git(['status','--porcelain'],tree.path),changes);
});

test('an already-counted lease stays accessible while its resource is in use',t=>{
  const {p}=pool(t,1),tree=p.take('884'),file=workerPresenceFile(tree.path),record=readFileSync(file,'utf8');
  const lock=fixture().held(tree.path+'.lock');assert.ok(lock);
  try{
    assert.equal(p.take('884').path,tree.path);assert.equal(p.attach('884').path,tree.path);
    assert.equal(readFileSync(file,'utf8'),record);
  }finally{lock.close();}
});

test('a landed hold still needs admission when taken again',t=>{
  let busy=false;
  const {p,observe}=pool(t,2,{users:()=>busy?[{pid:42,command:'worker',where:'its working directory'}]:[]});
  const tree=p.take('884');busy=true;assert.equal(p.release('884',tree.head).state,'kept');busy=false;
  assert.equal(p.trees().find(row=>row.path===tree.path)!.state,'landed');
  observe({freeBytes:FLOOR-1,freeInodes:1000});
  const record=readFileSync(workerPresenceFile(tree.path),'utf8');
  assert.throws(()=>p.take('884'),PoolFull);
  assert.equal(p.trees().find(row=>row.path===tree.path)!.state,'landed');
  assert.equal(readFileSync(workerPresenceFile(tree.path),'utf8'),record);
  observe({freeBytes:FLOOR,freeInodes:1000});
  assert.equal(p.take('884').state,'held');
});

/** The CLI's command parser, status output and exit mapping. */
const poolCli=(f:ObservedPool,...args:string[])=>f.cli(...args);

test("fast JSON runs nothing in a tree and looks at no process; the details do", async t => {
  const measured:string[] = [], looked:string[] = [];
  const f = pool(t, 4, { users: tree => { looked.push(tree); return []; }, targetBytes: tree => { measured.push(tree); return tree.endsWith("/1") ? 24 * GB : null; } });
  const {p,s,effects} = f;
  const held = p.take("1523-fast-status");
  p.detach("1523-fast-status");
  const detached = p.take("1524-detached-head");
  s.git(["switch","-q","--detach",detached.head],detached.path);
  writeFileSync(join(held.path,"pending.ts"),"export {};");
  writeFileSync(join(p.dir,"3","untracked.ts"),"export {};");
  mkdirSync(join(p.dir,"5"));
  const read = effects.run, ranIn:string[] = [];
  t.mock.method(effects,"run", (...args:Parameters<typeof read>) => { ranIn.push(args[2]); return read(...args); });
  looked.length = 0;

  const fast = await poolCli(f,"status","--json");
  assert.equal(fast.status,0,fast.stderr);
  assert.ok(ranIn.length > 0 && ranIn.every(cwd => cwd === s.root),ranIn.join("; "));
  assert.deepEqual(looked,[]);
  assert.deepEqual(measured,[]);
  const summary = JSON.parse(fast.stdout) as ReturnType<typeof statusJson>;
  assert.equal(summary.version,3);
  assert.deepEqual(summary.trees.map(row => [row.name,row.path,row.state,row.task,row.uncommitted,row.target_bytes]), [
    ["1",held.path,"held","1523-fast-status",null,null],
    ["2",detached.path,"held-detached","1524-detached-head",null,null],
    ["3",join(p.dir,"3"),"free",null,null,null],
    ["4",join(p.dir,"4"),"free",null,null,null],
    ["5",join(p.dir,"5"),"missing",null,null,null],
  ]);

  const detail = await poolCli(f,"status","--json","--details");
  assert.equal(detail.status,0,detail.stderr);
  assert.deepEqual(measured,["1","2","3","4","5"].map(name => join(p.dir,name)));
  const full = JSON.parse(detail.stdout) as ReturnType<typeof statusJson>;
  assert.equal(full.version,2);
  assert.equal(full.trees[0]!.uncommitted,1);
  assert.deepEqual(full.trees.map(row => row.state),["held","held-detached","dirty","free","missing"]);
  assert.deepEqual(looked,[join(p.dir,"3"),join(p.dir,"4")]);
  assert.equal(full.trees[0]!.target_bytes,24 * GB);
  for (const payload of [summary,full]) {
    const lookup = (issue:number) => payload.trees.find(row => row.task !== null && issueOfBranch(row.task) === issue);
    assert.equal(lookup(1523)?.path,held.path);
    assert.equal(lookup(1524)?.path,detached.path);
    assert.equal(lookup(152)?.path,undefined);
  }
  assert.deepEqual(summary,{
    ...full, version:3,
    trees:full.trees.map(row => ({
      ...row, state:row.state === "dirty" ? "free" : row.state, uncommitted:null, users:null, target_bytes:null,
    })),
  });
  assert.equal(detail.stdout,JSON.stringify(statusJson(p.dir,p.measured(p.statusTrees()),p.room(),NOW,p.trash()),null,2));
  const text = await poolCli(f,"status");
  assert.equal(text.status,0,text.stderr);
  assert.match(text.stdout,/task 1523-fast-status.*1 uncommitted.*target 24\.0 GB/);
});

test("the fast status says what the full one does of real checkouts, from their own files", t => {
  const s = scratchRepo(t, "pool-status"), dir = join(s.dir, "pool");
  fs.mkdirSync(dir);
  for (const name of ["1", "2", "3"]) s.git(["worktree", "add", "-q", "--detach", join(dir, name), "main"]);
  s.git(["switch", "-q", "-c", "884"], join(dir, "1"));
  s.commit({ "task.ts": "export {};\n" }, "the task's work", join(dir, "1"));
  s.commit({ "landed.ts": "export {};\n" }, "main moves on");
  s.git(["switch", "-q", "--detach", "main"], join(dir, "3"));
  const p = new Pool(dir, { root: s.root, env: s.env }, () => {}, { users: () => [] });
  const known = (tree: PoolTree<string[] | null>) => [tree.name, tree.state, tree.branch, tree.head, tree.ahead, tree.behind, tree.movedAt];
  const full = p.statusTrees();
  assert.deepEqual(full.map(row => [row.state, row.ahead, row.behind]), [["held", 1, 1], ["free", 0, 1], ["free", 0, 0]]);
  assert.ok(full.every(row => row.movedAt !== null && row.movedAt % 1000 === 0));
  assert.deepEqual(p.summaryTrees().map(known), full.map(known));
  fs.rmSync(join(s.git(["rev-parse", "--absolute-git-dir"], join(dir, "3")), "logs/HEAD"));
  assert.equal(p.summaryTrees()[2]!.movedAt, p.statusTrees()[2]!.movedAt, "without a reflog both use HEAD's own change");
});

const inUse=(tree:string)=>(error:unknown)=>error instanceof TreeInUse&&error instanceof PoolRetry&&poolExit(error)===75&&error.tree===tree
  &&error.message.includes('tree resource lock is held for '+tree);

for(const action of ['take','attach'] as const)test('a landed tree whose resource lock is held refuses for retry, unchanged, and resumes once released: '+action,async t=>{
  let busy=false;
  const f=pool(t,1,{users:()=>busy?[{pid:42,command:'worker',where:'its working directory'}]:[]}),{p,s}=f;
  const tree=p.take('884');busy=true;assert.equal(p.release('884',tree.head).state,'kept');busy=false;
  const file=workerPresenceFile(tree.path),record=readFileSync(file,'utf8'),inode=lstatSync(file).ino;
  const unchanged=()=>{
    const row=p.trees().find(row=>row.path===tree.path)!;
    assert.deepEqual([row.state,row.branch,row.head,p.landed().get('884')],['landed','884',tree.head,tree.head]);
    assert.equal(readFileSync(file,'utf8'),record);assert.equal(lstatSync(file).ino,inode,'no replacement record is published');
    assert.equal(s.git(['status','--porcelain'],tree.path),'');
  };
  const lock=fixture().held(tree.path+'.lock');assert.ok(lock);
  try{
    assert.throws(()=>p[action]('884'),inUse(tree.path));unchanged();
    const cli=await poolCli(f,action,'884');
    assert.equal(cli.status,75,cli.stdout+cli.stderr);assert.ok(cli.stderr.includes('tree resource lock is held for '+tree.path),cli.stderr);unchanged();
  }finally{lock.close();}
  const resumed=p[action]('884');
  assert.deepEqual([resumed.state,resumed.presence!.state,p.landed().size],['held','attached',0]);
});

test('a fresh take of a free tree whose resource lock is held refuses for retry with the tree untouched',async t=>{
  const f=pool(t,1),{p,s}=f,path=join(p.dir,'1');
  const observed=()=>({head:s.git(['rev-parse','HEAD'],path),branch:s.git(['branch','--show-current'],path),
    status:s.git(['status','--porcelain','--untracked-files=all','--ignored'],path),worktrees:s.git(['worktree','list','--porcelain'],s.root),
    branches:s.git(['for-each-ref','--format=%(refname) %(objectname)','refs/heads/'],s.root),presence:existsSync(workerPresenceFile(path))});
  const before=observed();assert.equal(before.branch,'');assert.equal(before.presence,false);
  const lock=fixture().held(path+'.lock');assert.ok(lock);
  try{
    assert.throws(()=>p.take('914'),inUse(path));assert.deepEqual(observed(),before);
    const cli=await poolCli(f,'take','--issue','914');
    assert.equal(cli.status,75,cli.stdout+cli.stderr);assert.ok(cli.stderr.includes('tree resource lock is held for '+path),cli.stderr);
    assert.deepEqual(observed(),before);
  }finally{lock.close();}
  const taken=p.take('914');
  assert.deepEqual([taken.name,taken.state,taken.branch,taken.presence!.state],['1','held','914','attached']);
});

test('reattachment below the floor reclaims other approved output before refusing',t=>{
  const f=pool(t,2),tree=f.p.take('884'),free=join(f.p.dir,'2'),debug=join(free,'target/debug');
  f.p.detach('884');mkdirSync(debug,{recursive:true});
  writeFileSync(join(free,'target/CACHEDIR.TAG'),'Signature: 8a477f597d28d172789f06886806bc55\n');
  const host={...f.p.capacity.host,disk:(path:string)=>({...f.p.capacity.host.disk(path),freeBytes:FLOOR-1+(existsSync(debug)?0:2*GB)})};
  const p=f.openPool(()=>{},{host,users:()=>[],reclamation:{services:[],ownership:()=>{}}});
  p.attach('884');assert.equal(workerPresence(tree.path,'884').state,'attached');assert.equal(existsSync(debug),false);
  assert.ok(p.room().ok);
});

test('a held take recovers inputs after presence publication failed on a fresh take',t=>{
  const {p,linked,effects}=pool(t,1),tree=join(p.dir,'1'),before=linked.length;
  const write=t.mock.method(effects,'writePresence',()=>{throw Error('presence publication failed');});
  assert.throws(()=>p.take('884'),/presence publication failed/);
  assert.equal(p.trees()[0]!.branch,'884');assert.equal(linked.length,before);
  write.mock.restore();p.take('884');assert.equal(linked.length,before+1);assert.equal(linked.at(-1),tree);
  assert.equal(workerPresence(tree,'884').unpublished,undefined);
});

test('ending a hold removes presence on give, landing reset and landed upkeep',t=>{
  let busy=false;
  const {p}=pool(t,2,{users:()=>busy?[{pid:42,command:'worker',where:'its working directory'}]:[]});
  const first=p.take('884');p.detach('884');p.give('884');assert.equal(existsSync(workerPresenceFile(first.path)),false);
  const second=p.take('885');p.release('885',second.head);assert.equal(existsSync(workerPresenceFile(second.path)),false);
  const third=p.take('886');busy=true;assert.equal(p.release('886',third.head).state,'kept');
  assert.ok(existsSync(workerPresenceFile(third.path)));busy=false;p.prune({now:NOW});
  assert.equal(existsSync(workerPresenceFile(third.path)),false);
});

test('ending a hold refuses a future presence version before changing Git',t=>{
  const {p,s}=pool(t,1),tree=p.take('884'),file=workerPresenceFile(tree.path),future=JSON.stringify({version:99});
  writeFileSync(file,future);
  assert.throws(()=>p.give('884'),/unsupported future state version/);
  assert.throws(()=>p.release('884',tree.head),/unsupported future state version/);
  assert.equal(s.git(['branch','--show-current'],tree.path),'884');assert.equal(readFileSync(file,'utf8'),future);
});

for(const action of ['attach','take'] as const)test('completed detached resume waits for the resource lock without changing presence: '+action,async t=>{
  const f=pool(t,1),{p}=f,tree=p.take('1031');
  assert.equal(p.detach('1031').presence!.state,'detached');
  const file=workerPresenceFile(tree.path),detached=readFileSync(file,'utf8');
  const lock=fixture().held(tree.path+'.lock');assert.ok(lock);
  try{
    assert.throws(()=>p[action]('1031'),inUse(tree.path));
    const cli=await poolCli(f,action,'1031');assert.equal(cli.status,75,cli.stdout+cli.stderr);
    assert.match(cli.stderr,/tree resource lock is held/);
    assert.equal(readFileSync(file,'utf8'),detached);
  }finally{lock.close();}
  assert.equal(p[action]('1031').presence!.state,'attached');
});

test('a branch switch leaves a detached record immutable and protected, with its exact cause named',t=>{
  const {p,s}=pool(t,2),tree=p.take('1031');
  p.detach('1031');const file=workerPresenceFile(tree.path),bytes=readFileSync(file,'utf8');
  s.git(['switch','-q','-c','1031-resumed'],tree.path);
  const presence=workerPresence(tree.path,'1031-resumed');assert.equal(presence.state,'attached');
  assert.match(presence.diagnostic!,/branch changed without presence publication: record names 1031, tree holds 1031-resumed/);
  assert.throws(()=>p.detach('1031-resumed'),/branch changed without presence publication/);
  for(const branch of ['1031','1031-resumed']){
    const mismatch=/record names 1031, tree holds 1031-resumed/;
    assert.throws(()=>p.take(branch),mismatch);
    assert.throws(()=>p.attach(branch),mismatch);
    assert.throws(()=>p.give(branch),mismatch);
  }
  const pruned=p.prune({now:NOW});assert.match(pruned.detachWaiting[0]!.why,/branch changed without presence publication/);
  assert.equal(readFileSync(file,'utf8'),bytes);
});

test('record makes a tree\'s record follow the branch switched to there, and repairs nothing else',async t=>{
  const f=pool(t,4),{p,s}=f,tree=p.take('1031'),other=p.take('1032');
  const file=workerPresenceFile(tree.path),bytes=()=>readFileSync(file,'utf8'),before=bytes();
  const refused=async(asked:string,why:RegExp)=>{
    const seen=bytes(),result=await poolCli(f,'record',asked);
    assert.equal(result.status,1,result.stdout);assert.match(result.stderr,why);assert.equal(bytes(),seen);
  };
  assert.equal(p.record('1031').presence!.state,'attached');assert.equal(bytes(),before,'a record that agrees is left as it is');
  s.git(['switch','-q','-c','1031-resumed'],tree.path);
  assert.match(workerPresence(tree.path,'1031-resumed').diagnostic!,new RegExp('`pool.ts record '+tree.path+'`'));
  const done=await poolCli(f,'record',tree.name);
  assert.equal(done.status,0,done.stderr);assert.equal(done.stdout,'pool tree 1, task 1031-resumed: attached');
  assert.deepEqual([JSON.parse(bytes()).branch,p.take('1031-resumed').path],['1031-resumed',tree.path]);
  assert.equal(p.detach('1031-resumed').presence!.state,'detached');
  // The branch another task's tree is recorded for, though that tree left it.
  s.git(['switch','-q','--detach','main'],other.path);s.git(['switch','-q','1032'],tree.path);
  await refused(tree.path,/pool tree 2's record names 1032 too/);
  s.git(['switch','-q','--detach','main'],tree.path);
  await refused(tree.path,/HEAD is detached/);
  s.git(['switch','-q','1031'],tree.path);writeFileSync(file,'{broken');
  await refused(tree.path,/worker\.json: /);
  await refused('9',/no pool tree is 9/);
});

test('v1 presence is what detach writes; corrupt, future and malformed records fail closed without repair',t=>{
  const {p}=pool(t,1),tree=p.take('1031'),file=workerPresenceFile(tree.path),row=JSON.parse(readFileSync(file,'utf8'));
  assert.equal(row.version,1);assert.equal(workerPresence(tree.path,'1031').state,'attached');
  assert.doesNotThrow(()=>assertStateVersion(JSON.parse(readFileSync(file,"utf8")),1,file),'an old mutator still reads it as its own');
  p.detach('1031');assert.equal(JSON.parse(readFileSync(file,'utf8')).version,1);
  for(const body of ['{broken',JSON.stringify({version:99}),JSON.stringify({...row,version:2,state:'detach-pending',detachRequest:{}}),
    JSON.stringify({...row,version:2,state:'gone',detachedAt:null})]){
    writeFileSync(file,body);const presence=workerPresence(tree.path,'1031');assert.equal(presence.state,'attached');assert.ok(presence.diagnostic);
    assert.throws(()=>p.detach('1031'));p.prune({now:NOW});assert.equal(readFileSync(file,'utf8'),body);
  }
});

test('detach CLI exits zero once the detach is recorded, also while the tree is in use, and nonzero only for an unrecorded request',async t=>{
  const f=pool(t,1),tree=f.p.take('1031'),file=workerPresenceFile(tree.path);
  const detached=await poolCli(f,'detach','1031');assert.equal(detached.status,0,detached.stderr);assert.match(detached.stdout,/task 1031: detached/);
  f.p.attach('1031');const resource=fixture().held(tree.path+'.lock');assert.ok(resource);
  try{
    const busy=await poolCli(f,'detach','1031');assert.equal(busy.status,0,busy.stderr);assert.match(busy.stdout,/task 1031: detached/);
    assert.equal(workerPresence(tree.path,'1031').state,'detached');
  }finally{resource.close();}
  for(const body of ['{broken',JSON.stringify({version:99}),JSON.stringify({...JSON.parse(readFileSync(file,'utf8')),branch:'1031-old'})]){
    writeFileSync(file,body);const refused=await poolCli(f,'detach','1031');assert.equal(refused.status,1);assert.match(refused.stderr,/pool: .*worker.json/);
    assert.equal(readFileSync(file,'utf8'),body);
  }
  rmSync(file);chmodSync(f.p.dir,0o500);
  try{
    const unwritable=await poolCli(f,'detach','1031');assert.equal(unwritable.status,1);assert.match(unwritable.stderr,/pool:.*EACCES/);assert.equal(existsSync(file),false);
  }finally{chmodSync(f.p.dir,0o755);}
  const missing=await poolCli(f,'detach','absent');assert.equal(missing.status,1);assert.match(missing.stderr,/pool: no pool tree holds branch absent/);
});

test('a reclaimed task reattaches, rebuilds Cargo output and runs its committed branch test',t=>{
  const {p,s,observe}=pool(t,1),tree=p.take('884');
  const src='src/main.rs',testPath='branch.test.mjs',output=join(tree.path,'target/nts-dev');
  const branchTest='retained branch artifact: task 884';
  const tip=s.commit({[src]:'fn main() { println!("task 884"); }', [testPath]:branchTest},'branch build and test',tree.path);
  const artifact=join(output,'branch-fixture');
  const build=()=>{
    p.capacity.admitSync(join(tree.path,'target'),'the branch build');
    assert.equal(s.git(['rev-parse','HEAD'],tree.path),tip);
    assert.equal(readFileSync(join(tree.path,src),'utf8'),'fn main() { println!("task 884"); }');
    mkdirSync(output,{recursive:true});
    writeFileSync(join(tree.path,'target/CACHEDIR.TAG'),'Signature: 8a477f597d28d172789f06886806bc55\n');
    writeFileSync(artifact,'task 884');
  };
  build();assert.ok(existsSync(artifact));
  p.detach('884');observe({freeBytes:44*GB,freeInodes:1000});
  const report=p.capacity.reclaim(p.dir)!;assert.deepEqual(report.removed.map(row=>row.kind),['detached-build-output'],JSON.stringify(report));
  assert.equal(existsSync(join(tree.path,'target')),false);
  observe({freeBytes:100*GB,freeInodes:1000});
  p.take('884');assert.equal(workerPresence(tree.path,'884').state,'attached');build();
  assert.match(readFileSync(join(tree.path,testPath),'utf8'),/retained branch artifact/);
  assert.equal(readFileSync(artifact,'utf8'),'task 884');
});

test('take admits by statfs alone: held cold trees promise nothing',t=>{
  const {p,observe}=pool(t,4);
  observe({freeBytes:FLOOR,freeInodes:100});
  for(const branch of ['fix/a','fix/b','fix/c','fix/d'])assert.equal(p.take(branch).state,'held','at the floor, every take is admitted');
  assert.deepEqual(p.room(),{ok:true,freeBytes:FLOOR,floorBytes:FLOOR,mount:'/',why:null});
  observe({freeBytes:FLOOR-1,freeInodes:100});
  assert.throws(()=>p.take('fix/e'),(error:unknown)=>error instanceof PoolFull&&error.room.freeBytes===FLOOR-1&&/below its 40\.0 GB floor/.test(error.message));
  assert.deepEqual(names(p),['1 held fix/a','2 held fix/b','3 held fix/c','4 held fix/d'],'a refused take switches no branch');
});

test('a detach-pending tree a live process still uses is migrated to detached, and reclamation still refuses its output',t=>{
  const UUID='0f0e0d0c-0b0a-4908-8706-050403020100';
  let observeUsers=(_tree:string):TreeUser[]=>[];
  const ownership=(tree:string)=>{const users=observeUsers(tree);if(users.length)throw Error(describeUsers(users)+' uses it');};
  const {p,observe}=pool(t,1,{reclamation:{services:[],ownership}}),tree=p.take('1031'),target=join(tree.path,'target');
  mkdirSync(target);writeFileSync(join(target,'CACHEDIR.TAG'),'Signature: 8a477f597d28d172789f06886806bc55\n');
  for(const name of ['nts-dev','clippy'] as const){const output=join(target,name);mkdirSync(output);completeBuild(tree.path,name,output);}
  // The writer before this change left this pending request while the worker's process still ran.
  const root=lstatSync(tree.path);
  writeFileSync(workerPresenceFile(tree.path),JSON.stringify({version:2,branch:'1031',dev:root.dev,ino:root.ino,state:'detach-pending',detachedAt:null,
    detachRequest:{id:UUID,at:NOW,pid:42,identity:UUID+' 42 1'},pendingReason:'pid 42 worker still uses it'})+'\n');
  const worker=observedProcess(fixture(),42,'cat');
  fixture().files.symlinkSync(tree.path,join(worker.task,'cwd'));
  observeUsers=worker.users;
  try{
    observe({freeBytes:FLOOR-1,freeInodes:1000});
    const pruned=p.prune({now:NOW});
    assert.deepEqual(pruned.migrated.map(row=>row.path),[tree.path]);
    assert.equal(JSON.parse(readFileSync(workerPresenceFile(tree.path),'utf8')).version,1);
    assert.deepEqual(workerPresence(tree.path,'1031'),{state:'detached',detachedAt:NOW});
    const kept=pruned.reclamation!.kept.find(row=>row.root.startsWith(target));
    assert.ok(kept&&new RegExp('pid '+worker.pid).test(kept.reason),JSON.stringify(pruned.reclamation));
    assert.ok(existsSync(join(target,'nts-dev/.observed-completion')),'the live worker keeps its output');
  }finally{fixture().files.rmSync(worker.task,{recursive:true});observeUsers=()=>[];}
  const after=p.capacity.reclaim(p.dir)!;
  assert.ok(after.removed.some(row=>row.kind==='detached-build-output'),'once the worker is gone, its output is reclaimable');
});

test("a branch checked out outside the pool is not taken", t => {
  const { s, p } = pool(t);
  s.git(["switch", "-q", "-c", "mine"]);
  assert.throws(() => p.take("mine"), /checked out in .* outside the pool/);
});

test("giving a tree back detaches it at main, keeps the branch and the target; uncommitted work refuses it", t => {
  const { s, p } = pool(t);
  const tree = p.take("fix/a");
  const work = s.commit({ "src/w.txt": "work\n" }, "work", tree.path);
  writeFileSync(join(tree.path, "src/w.txt"), "unsaved\n");
  assert.throws(() => p.give("fix/a"), /uncommitted changes, kept: .*src\/w.txt.*--discard/);
  assert.equal(readFileSync(join(tree.path, "src/w.txt"), "utf8"), "unsaved\n", "nothing was touched");
  writeFileSync(join(tree.path, "src/w.txt"), "work\n");
  mkdirSync(join(tree.path, "target"), { recursive: true });
  writeFileSync(join(tree.path, "target/built"), "warm\n");
  const given = p.give("fix/a");
  assert.equal(given.tree.state, "free");
  assert.equal(given.tree.head, s.git(["rev-parse", "main"]));
  assert.deepEqual(given.branch, [], "the branch is not touched");
  assert.equal(s.git(["rev-parse", "fix/a"]), work, "the task's branch keeps its work");
  assert.ok(existsSync(join(tree.path, "target/built")), "the target stays warm");
  assert.throws(() => p.give("nothing"), /no pool tree is nothing/);
});

test("give --discard drops the task: its uncommitted work and its branch, here and on origin, and keeps the tree warm", t => {
  const { s, p } = pool(t);
  const a = p.take("fix/a");
  s.commit({ "src/a.txt": "dropped\n" }, "work to drop", a.path);
  s.git(["push", "-q", "origin", "fix/a"], a.path);
  writeFileSync(join(a.path, "notes.txt"), "untracked\n");
  mkdirSync(join(a.path, "target"), { recursive: true });
  writeFileSync(join(a.path, "target/built"), "warm\n");
  const dropped = p.give("fix/a", { discard: true });
  assert.equal(dropped.tree.state, "free");
  assert.equal(dropped.tree.head, s.git(["rev-parse", "main"]));
  assert.deepEqual(dropped.branch.map(b => `${b.where} ${b.state}`), ["local deleted", "remote deleted"]);
  assert.equal(s.git(["branch", "--list", "fix/a"]), "");
  assert.equal(s.git(["ls-remote", "--heads", "origin", "fix/a"]), "");
  assert.ok(!existsSync(join(a.path, "notes.txt")), "its uncommitted work is dropped");
  assert.ok(existsSync(join(a.path, "target/built")), "its target stays warm");
  // origin moved past the tip given back: that work is not this task's to drop.
  const b = p.take("fix/b");
  const tip = s.commit({ "src/b.txt": "b\n" }, "b", b.path);
  s.git(["push", "-q", "origin", "fix/b"], b.path);
  const beyond = s.git(["commit-tree", "-p", tip, "-m", "pushed from elsewhere", `${tip}^{tree}`]);
  s.git(["push", "-q", "origin", `${beyond}:refs/heads/fix/b`]);
  const kept = p.give("fix/b", { discard: true });
  assert.deepEqual(kept.branch.map(o => `${o.where} ${o.state}`), ["local deleted", "remote kept"]);
  assert.match(kept.branch[1]!.reason ?? "", new RegExp(`origin/fix/b is at ${beyond.slice(0, 12)}, with commits ${tip.slice(0, 12)} does not have`));
  assert.equal(s.git(["ls-remote", "--heads", "origin", "fix/b"]).split("\t")[0], beyond);
});

test("after its task lands, the tree is reset to the new main, unless it holds uncommitted work", t => {
  const { s, p } = pool(t);
  const a = p.take("fix/a"), b = p.take("fix/b");
  s.commit({ "src/landed.txt": "landed\n" }, "landed");
  const released = p.release("fix/a", a.head);
  assert.equal(released.state, "reset");
  assert.equal(released.tree?.head, s.git(["rev-parse", "main"]));
  assert.ok(existsSync(join(a.path, "src/landed.txt")));
  writeFileSync(join(b.path, "left.txt"), "left behind\n");
  const kept = p.release("fix/b", b.head);
  assert.equal(kept.state, "kept");
  assert.match(kept.reason ?? "", /uncommitted changes: \?\? left.txt; it stays on its branch, and the next upkeep resets it once they are gone and nothing uses it/);
  assert.equal(p.release("fix/none", b.head).state, "none");
  const status = describePool(p.trees(), NOW);
  assert.match(status, / 1 {2}\S+ {2}free, idle 0m/);
  assert.match(status, / 2 {2}\S+ {2}landed fix\/b \(1 behind\), 1 uncommitted, idle 0m/);
  // Its work left: the upkeep keeps it, and resets it once the work is gone.
  assert.match(pruneLines(p.prune({ now: NOW })).join("\n"), /^pool: kept tree 2 on its landed branch fix\/b: it has uncommitted changes: \?\? left.txt$/m);
  rmSync(join(b.path, "left.txt"));
  const settled = p.prune({ now: NOW });
  assert.deepEqual(settled.released.map(r => `${r.tree.name} ${r.branch}: ${r.outcome.map(o => `${o.where} ${o.state}`).join(", ")}`), ["2 fix/b: local deleted"]);
  assert.deepEqual(names(p), ["1 free", "2 free"]);
  assert.equal(p.landed().size, 0, "its mark goes with it");
});

test("a tree a process still uses stays on its landed branch, says what uses it, and the upkeep resets it once nothing does", t => {
  let observeUsers=(_tree:string):TreeUser[]=>[];
  const { s, p } = pool(t,2,{users:tree=>observeUsers(tree)});
  const a = p.take("fix/a");
  const tip = s.commit({ "src/a.txt": "the task's change\n" }, "the task's change", a.path);
  // An agent's test, or a person's shell, with its working directory in the tree.
  const shell=observedProcess(fixture(),42,'cat');
  fixture().files.symlinkSync(a.path,join(shell.task,'cwd'));
  observeUsers=shell.users;
  s.commit({ "src/landed.txt": "landed\n" }, "landed");
  const kept = p.release("fix/a", tip);
  assert.equal(kept.state, "kept");
  assert.equal(kept.reason, `pool tree 1 stays on its branch while pid ${shell.pid} cat (its working directory) still uses it `
    + "(a shell or editor with its working directory there counts too); the next upkeep resets it once nothing does");
  assert.deepEqual(names(p), ["1 landed fix/a", "2 free"]);
  assert.equal(p.landed().get("fix/a"), tip, "marked landed at the commit that landed");
  assert.match(describePool(p.statusTrees(), NOW), new RegExp(` 1 {2}\\S+ {2}landed fix/a \\(1 ahead of main, 1 behind\\), kept while pid ${shell.pid} cat \\(its working directory\\) still uses it, idle 0m`));
  assert.throws(() => s.git(["branch", "-D", "fix/a"]), /checked out|used by worktree/, "its branch stays with its tree");
  const waiting = p.prune({ now: NOW });
  assert.deepEqual(waiting.released, []);
  assert.deepEqual(pruneLines(waiting), [`pool: kept tree 1 on its landed branch fix/a: pid ${shell.pid} cat (its working directory) still uses it (a shell or editor with its working directory there counts too)`]);
  assert.equal(p.take("fix/b").name, "2", "a landed tree is not free");
  const statusFile=join(shell.task,"status"),text=fixture().processFiles.text;
  const reads:string[]=[];
  const files={...fixture().processFiles,text(path:string){
    reads.push(path);
    if(path===statusFile)throw Object.assign(Error("ESRCH: no such process, read"),{code:"ESRCH",syscall:"read"});
    return text(path);
  }};
  observeUsers=tree=>treeUsers(tree,{...shell.options,files});
  assert.match(p.statusTrees()[0]!.ownershipError!,/unreadable process ownership/,"a still-live birth cannot certify idle after ESRCH");
  assert.match(p.prune({now:NOW}).waiting[0]!.why,/complete observation/);
  fixture().files.rmSync(shell.task,{recursive:true});
  assert.deepEqual(p.statusTrees()[0]!.users,[]);
  assert.equal(p.statusTrees()[0]!.ownershipError,undefined,"a departed PID is ignored after an ESRCH read without a path");
  assert.ok(reads.includes(join(shell.task,"stat")),"the process is rechecked");
  assert.match(describePool(p.statusTrees(), NOW), / 1 {2}\S+ {2}landed fix\/a \(1 ahead of main, 1 behind\), reset at the next upkeep, idle 0m/);
  const log: string[] = [], settled = p.prune({ now: NOW, log: line => log.push(line) });
  assert.deepEqual(settled.released.map(r => `${r.tree.name} ${r.branch}: ${r.outcome.map(o => `${o.where} ${o.state}`).join(", ")}`), ["1 fix/a: local deleted"]);
  assert.deepEqual(log, ["pool: reset tree 1, whose task fix/a landed, now that nothing uses it; its branch here deleted"]);
  assert.deepEqual(names(p), ["1 free", "2 held fix/b"]);
  assert.equal(p.trees()[0]!.head, s.git(["rev-parse", "main"]), "at the newest main");
  assert.equal(p.landed().size, 0);
});

test('read-only pool status names a failed ownership observation while reset still refuses',async t=>{
  let owned:string|undefined,unreadable=false;
  const failure=new TreeOwnershipUnavailable([Error('EACCES: supplied unreadable tool process')]);
  const {s,p}=pool(t,2,{users:path=>{
    if(path!==owned)return [];
    if(unreadable)throw failure;
    return [{pid:42,command:'worker',where:'its working directory'}];
  }});
  const a=p.take('fix/status'),tip=s.git(['rev-parse','HEAD'],a.path);
  owned=a.path;
  assert.equal(p.release('fix/status',tip).state,'kept');unreadable=true;
  assert.deepEqual(names(p),['1 landed fix/status','2 free'],'a failed observation on a landed tree leaves the idle checkout available');
  assert.match(p.prune({now:NOW}).waiting[0]!.why,/^tree ownership keeps root: EACCES/);
  const trees=p.statusTrees();assert.equal(trees[0]!.ownershipError,failure.message);
  assert.equal(trees[1]!.state,'free');
  const output:string[]=[];t.mock.method(console,'log',(...values:unknown[])=>output.push(values.map(String).join(' ')));
  assert.equal(reportPoolStatus(p,false,console,NOW),0);assert.match(output.pop()!,/ownership observation failed; kept: tree ownership keeps root: EACCES/);
  assert.equal(reportPoolStatus(p,true,console,NOW),0);
  const model=JSON.parse(output.pop()!) as {trees:{path:string;ownership_error?:string}[]};
  assert.equal(model.trees[0]!.path,a.path);assert.equal(model.trees[0]!.ownership_error,failure.message);
  const fast=await poolCli(fixture(),'status','--json');
  assert.equal(fast.status,0,fast.stderr);
  const [landed]=(JSON.parse(fast.stdout) as ReturnType<typeof statusJson>).trees;
  assert.equal(landed!.state,'landed');
  assert.deepEqual([landed!.users,landed!.ownership_error],[null,undefined],'the fast report looks at no process');
  assert.equal(s.git(['rev-parse','HEAD'],a.path),tip,'read-only reporting never resets the tree');
});

test("a landed tree a unit names, or whose units cannot be read, waits by name and the pass goes on", t => {
  let blocked = true;
  const f = pool(t, 0), p = f.openPool(() => {}, { host: f.p.capacity.host, users: () => [], reclamation: { services: [], ownership: tree => {
    if (blocked && tree.endsWith("/1")) throw new TreeOwned("unit left.service owns ExecStart argument " + tree + "/entry.ts");
    if (blocked && tree.endsWith("/2")) throw new TreeOwnershipUnavailable([Error("EACCES reading process 42")]);
  } } });
  for (const task of ["fix/a", "fix/b", "fix/c"]) {
    const tree = p.take(task), landed = p.release(task, tree.head);
    assert.equal(landed.state, task === "fix/c" ? "reset" : "kept");
    if (task === "fix/a") assert.match(landed.reason!, /unit left\.service owns ExecStart argument .*the next upkeep resets it/);
  }
  const pass = p.prune({ now: NOW });
  assert.deepEqual(pass.waiting.map(row => row.tree.name), ["1", "2"]);
  assert.match(pass.waiting[0]!.why, /^unit left\.service owns ExecStart argument/);
  assert.match(pass.waiting[1]!.why, /EACCES reading process 42.*complete observation/);
  assert.ok(pass.reclamation, "the disk reclamation after the resets still runs");
  blocked = false;
  assert.deepEqual(p.prune({ now: NOW }).released.map(row => row.branch), ["fix/a", "fix/b"]);
});

test("the upkeep waits for another command's pool operation; one that lasts past the wait ends it", t => {
  const f = pool(t, 0), { p } = f, tree = p.take("fix/a"), log: string[] = [];
  writeFileSync(join(tree.path, "left.txt"), "left\n");
  assert.equal(p.release("fix/a", tree.head).state, "kept");
  rmSync(join(tree.path, "left.txt"));
  let other = f.held(join(p.dir, ".operations.lock")), waited = 0;
  assert.ok(other);
  f.effects.pause = ms => { waited += ms; };
  assert.throws(() => p.take("fix/b"), TreeInUse);
  assert.equal(waited, 0, "a take refuses at once: its caller asks again");
  assert.throws(() => p.prune({ now: NOW, log: line => log.push(line) }), TreeInUse);
  assert.deepEqual([waited, log], [OPERATION_WAIT_MS, []]);
  f.effects.pause = () => { other?.close(); other = null; };
  assert.deepEqual(p.prune({ now: NOW, log: line => log.push(line) }).released.map(row => row.branch), ["fix/a"]);
  assert.equal(log.length, 1);
});

test("a pass that stops early has said each reset it made", t => {
  let defect = false, busy = false;
  const f = pool(t, 0), p = f.openPool(() => {}, { host: f.p.capacity.host, users: () => [], reclamation: { services: [], ownership: tree => {
    if (defect ? tree.endsWith("/2") : busy) throw defect ? new TypeError("a defect") : new TreeOwned("unit work.service owns " + tree);
  } } });
  for (const task of ["fix/a", "fix/b"]) { const tree = p.take(task); busy = true; assert.equal(p.release(task, tree.head).state, "kept"); busy = false; }
  defect = true;
  const log: string[] = [];
  assert.throws(() => p.prune({ now: NOW, log: line => log.push(line) }), TypeError);
  assert.deepEqual(log, ["pool: reset tree 1, whose task fix/a landed, now that nothing uses it; its branch here deleted"]);
});

test("a landed branch that moves on is its task's again: its mark goes and its tree stays held", t => {
  let observeUsers=(_tree:string):TreeUser[]=>[];
  const { s, p } = pool(t,2,{users:tree=>observeUsers(tree)});
  const a = p.take("fix/a");
  const shell=observedProcess(fixture(),42,'cat');
  fixture().files.symlinkSync(a.path,join(shell.task,'cwd'));
  observeUsers=shell.users;
  try {
    assert.equal(p.release("fix/a", a.head).state, "kept");
    assert.deepEqual(names(p), ["1 landed fix/a", "2 free"]);
    s.commit({ "src/next.txt": "the next slice\n" }, "the next slice", a.path);
    assert.deepEqual(names(p), ["1 held fix/a", "2 free"], "a new commit: the task goes on");
    p.prune({ now: NOW });
    assert.equal(p.landed().size, 0, "the upkeep drops the mark");
    // A landing of a commit its tree has gone past leaves the tree as it is, unmarked.
    const past = p.release("fix/a", a.head);
    assert.deepEqual([past.state, past.reason], ["kept", "pool tree 1 has commits past the one that landed, so it stays its task's"]);
    assert.deepEqual([names(p), p.landed().size], [["1 held fix/a", "2 free"], 0]);
    // Asked for again, a landed task's tree is its own again too.
    const tip = s.git(["rev-parse", "HEAD"], a.path);
    assert.equal(p.release("fix/a", tip).state, "kept");
    assert.equal(p.take("fix/a").state, "held");
    assert.equal(p.landed().size, 0);
  } finally { fixture().files.rmSync(shell.task,{recursive:true});observeUsers=()=>[]; }
  assert.equal(s.git(["rev-parse", "--abbrev-ref", "HEAD"], a.path), "fix/a");
});

const WEEK = 7 * DAY;
for (const presence of ["detached", "attached"] as const) test(`the upkeep gives back an idle tree with ${presence} presence and take restores its branch`, t => {
  const { p, s, at, withTime } = pool(t, 1);
  const tree = at(WEEK).take("fix/idle");
  const tip = withTime(NOW - WEEK, () => s.commit({ "work.txt": "keep this commit\n" }, "task work", tree.path));
  if (presence === "detached") p.detach("fix/idle");
  assert.equal(workerPresence(tree.path, "fix/idle")?.state, presence);

  const log: string[] = [];
  p.prune({ now: NOW, log: line => log.push(line) });
  assert.deepEqual(names(p), ["1 free"]);
  assert.match(log.join("\n"), /gave back tree 1.*fix\/idle/);
  assert.equal(s.git(["rev-parse", "refs/heads/fix/idle"]), tip);
  const resumed = p.take("fix/idle");
  assert.equal(resumed.head, tip);
  assert.equal(readFileSync(join(resumed.path, "work.txt"), "utf8"), "keep this commit\n");
});

test("the upkeep keeps recent, dirty, busy and detached HEAD checkouts", t => {
  let observeUsers = (_path: string): TreeUser[] => [];
  const { p, s, at, files, withTime } = pool(t, 4, { users: path => observeUsers(path) });
  const recent = at(WEEK - DAY / 24).take("fix/recent");
  const dirty = at(WEEK).take("fix/dirty");
  const busy = at(WEEK).take("fix/busy");
  const detached = at(WEEK).take("fix/detached");
  for (const tree of [recent, dirty, busy]) p.detach(tree.branch!);
  writeFileSync(join(dirty.path, "left.txt"), "keep this file\n");
  const shell = observedProcess(fixture(), 42, "cat");
  files.symlinkSync(busy.path, join(shell.task, "cwd"));
  observeUsers = shell.users;
  withTime(NOW - WEEK, () => s.git(["switch", "-q", "--detach", "HEAD"], detached.path));

  const log: string[] = [];
  p.prune({ now: NOW, log: line => log.push(line) });
  assert.deepEqual(p.trees().map(tree => tree.branch), [recent.branch, dirty.branch, busy.branch, null]);
  assert.equal(readFileSync(join(dirty.path, "left.txt"), "utf8"), "keep this file\n");
  const lines = log.join("\n");
  assert.match(lines, /fix\/dirty.*uncommitted changes/);
  assert.match(lines, /fix\/busy.*pid 42 cat/);
  assert.match(lines, /tree 4.*HEAD is detached/);
});

function realUpkeepPool(t: TestContext, name: string) {
  const s = scratchRepo(t, name), dir = join(s.dir, "pool");
  s.commit({ ".gitignore": "/target\n", "Cargo.toml": "[workspace]\n[profile.nts-dev]\ndebug=0\n" }, "build policy");
  s.env.GIT_COMMITTER_DATE = `@${NOW / 1000} +0000`;
  const host = hostObservations(ownMemory(join(s.dir, "observations"), { disk: { freeBytes: 1000 * GB, freeInodes: 2 ** 30 } }));
  const p = new Pool(dir, { root: s.root, env: s.env }, undefined, { host, users: () => [], reclamation: { services: [], ownership: () => {} } });
  return { s, p };
}

test("the upkeep keeps an idle tree whose Git switch fails and continues", t => {
  const { s, p } = realUpkeepPool(t, "pool-switch-refusal");
  s.env.GIT_COMMITTER_DATE = `@${(NOW - WEEK) / 1000} +0000`;
  p.init(2);
  const blocked = p.take("fix/blocked");
  p.take("fix/idle");
  p.detach("fix/blocked");
  p.detach("fix/idle");
  const lock = join(s.git(["rev-parse", "--absolute-git-dir"], blocked.path), "index.lock");
  fs.writeFileSync(lock, "");
  assert.equal(s.git(["status", "--porcelain"], blocked.path), "");
  s.env.GIT_COMMITTER_DATE = `@${NOW / 1000} +0000`;

  const log: string[] = [];
  const pass = p.prune({ now: NOW, log: line => log.push(line) });
  assert.match(log[0]!, /kept idle tree 1.*fix\/blocked.*index\.lock/);
  assert.deepEqual(names(p), ["1 held fix/blocked", "2 free"]);
  assert.equal(p.trees()[0]!.presence?.state, "detached");
  assert.ok(pass.reclamation, "disk reclamation still runs");

  fs.unlinkSync(lock);
  p.prune({ now: NOW });
  assert.deepEqual(names(p), ["1 free", "2 free"]);
});

test("the upkeep unlinks target aliases in free checkouts without following them", t => {
  const { s, p } = realUpkeepPool(t, "pool-target-links");
  const [whole, child] = p.init(2), external = join(s.dir, "external");
  const wholeTarget = join(whole!.path, "target"), childTarget = join(child!.path, "target");
  fs.mkdirSync(external);
  fs.writeFileSync(join(external, "keep"), "external output\n");
  fs.symlinkSync(join(external, "keep"), join(external, "link"));
  fs.symlinkSync(external, wholeTarget);
  fs.mkdirSync(join(childTarget, "physical"), { recursive: true });
  fs.symlinkSync(external, join(childTarget, "alias"));
  fs.symlinkSync(external, join(childTarget, "physical", "nested"));

  p.prune({ now: NOW });
  assert.equal(fs.lstatSync(wholeTarget, { throwIfNoEntry: false }), undefined);
  assert.equal(fs.lstatSync(join(childTarget, "alias"), { throwIfNoEntry: false }), undefined);
  assert.equal(fs.readFileSync(join(external, "keep"), "utf8"), "external output\n");
  assert.equal(fs.readlinkSync(join(external, "link")), join(external, "keep"));
  assert.equal(fs.readlinkSync(join(childTarget, "physical", "nested")), external);
});

test("the upkeep removes free trees idle past the limit, cold ones first, keeps the warm minimum, and never touches a held or dirty tree", t => {
  assert.equal(IDLE_LIMIT_MS, DAY / 2);
  assert.equal(WARM_MINIMUM, 2);
  const { s, p, at, freedAt, effects } = pool(t, 0);
  at(6 * DAY).init(6);
  // 1: held since six days ago; 2 and 3: free for five days, 2 warm and 3 cold; 4: free for four days, warm;
  // 5: free since now, warm; 6: detached with work nobody committed, for five days.
  at(6 * DAY).take("fix/held");
  for (const n of ["2", "4", "5"]) {
    const tree=join(p.dir,n);mkdirSync(join(tree,'target/nts-dev'),{recursive:true});
    writeFileSync(join(tree,'target/CACHEDIR.TAG'),'Signature: 8a477f597d28d172789f06886806bc55\n');
    completeBuild(tree,'nts-dev',join(tree,'target/nts-dev'));
  }
  freedAt("2", 5 * DAY); freedAt("3", 5 * DAY); freedAt("4", 4 * DAY); freedAt("5", 0); freedAt("6", 5 * DAY);
  writeFileSync(join(p.dir, "6", "uncommitted.txt"), "nobody committed this\n");
  // A sealed folder in a removed tree's target: its write permission comes back before it goes.
  mkdirSync(join(p.dir, "2", "target/nts-dev/sealed/inner"), { recursive: true });
  writeFileSync(join(p.dir, "2", "target/nts-dev/sealed/inner/file"), "read-only\n");
  chmodSync(join(p.dir, "2", "target/nts-dev/sealed/inner"), 0o555); chmodSync(join(p.dir, "2", "target/nts-dev/sealed"), 0o555);
  assert.deepEqual(names(p), ["1 held fix/held", "2 free", "3 free", "4 free", "5 free", "6 dirty"]);

  const phases: string[] = [];
  const log: string[] = [], after: string[] = [], { run } = effects;
  effects.run = (git, args, cwd) => { if (phases.at(-1) === "disk reclamation ends") after.push(args[0]!); return run(git, args, cwd); };
  const pruned = p.prune({ now: NOW, log: line => log.push(line), phase: name => { phases.push(`${name} starts`); return () => phases.push(`${name} ends`); } });
  effects.run = run;
  assert.equal(pruned.free, 4);
  assert.equal(after.includes("status"), false, "counting what is left runs nothing in a tree");
  assert.deepEqual(phases, ["landed tree resets", "worker presence migration", "landed branch cleanup", "idle tree returns", "free target links", "disk reclamation"]
    .flatMap(name => [`${name} starts`, `${name} ends`]), "each phase is named as it starts and ends, so a hang names its phase");
  assert.deepEqual(pruned.removed.map(r => r.name), ["3"], "the unbuilt checkout goes through Git");
  assert.deepEqual(pruned.reclamation?.removed.map(row=>row.kind),['unbuilt-checkout','free-build-output']);
  assert.ok(existsSync(join(p.dir,'2')), 'a built checkout survives output eviction');
  assert.equal(existsSync(join(p.dir,'2/target')),false);
  for(const n of ['4','5'])assert.ok(existsSync(join(p.dir,n,'target/nts-dev')),'two useful targets stay warm');
  assert.equal(s.git(["rev-parse", "--abbrev-ref", "HEAD"], join(p.dir, "1")), "fix/held");
  assert.equal(readFileSync(join(p.dir, "6", "uncommitted.txt"), "utf8"), "nobody committed this\n");
  assert.deepEqual(log.filter(line => line.startsWith("disk: removed ")).map(line => /^disk: removed (\S+), (\S+), /.exec(line)?.slice(1)),
    pruned.reclamation?.removed.map(row => [row.root, row.kind]), "each removal is said once");
  assert.deepEqual(p.prune({now:NOW}).removed.map(row=>row.name),['2'],'a later idle upkeep can remove the now unbuilt checkout');
  assert.deepEqual(names(p), ["1 held fix/held", "4 free", "5 free", "6 dirty"]);
  assert.throws(()=>p.prune({keep:1,now:NOW}),/at least two warm/);
  assert.deepEqual(p.prune({now:NOW}).reclamation?.removed,[]);

});

test("the upkeep removes a free tree of the home at once while new trees go on a second disk", t => {
  const added = { folder: "/data/pool", freeBytes: 1000 * GB }, { p } = pool(t, 3, { added });
  const output = join(p.dir, "1", "target/nts-dev");
  mkdirSync(output, { recursive: true });
  writeFileSync(join(p.dir, "1/target/CACHEDIR.TAG"), "Signature: 8a477f597d28d172789f06886806bc55\n");
  completeBuild(join(p.dir, "1"), "nts-dev", output);
  p.take("fix/a");
  added.freeBytes = FLOOR - 1;
  assert.deepEqual(p.prune({ now: NOW }).reclamation?.removed, [], "that disk is full, so tasks take the home's");
  assert.equal(p.take("fix/b").path, join(p.dir, "1"), "warm");
  p.give("fix/b");
  added.freeBytes = 1000 * GB;
  assert.deepEqual(p.prune({ now: NOW }).removed.map(row => row.name), ["2", "3"], "unbuilt; the build output of 1 goes first");
  assert.deepEqual(p.prune({ now: NOW }).removed.map(row => row.name), ["1"]);
  assert.deepEqual(names(p), ["101 held fix/a"]);
});

test("status shows each tree's state, task, idle time and target size, for a scheduler too", t => {
  const { p } = pool(t, 2, { targetBytes: tree => tree.endsWith("/1") ? 24 * GB : null });
  p.take("fix/a");
  const trees = p.measured(p.statusTrees()), room = p.room();
  const text = describePool(trees, NOW);
  assert.match(text, / 1 {2}\S+ {2}task fix\/a, idle 0m, target 24\.0 GB/);
  assert.match(text, / 2 {2}\S+ {2}free, idle 0m, no target/);
  const json = statusJson(p.dir, trees, room, NOW);
  assert.equal(json.version, 2);
  assert.equal(json.room.ok, true);
  assert.deepEqual(json.room, { ok: true, free_bytes: 1000 * GB, floor_bytes: FLOOR, mount: "/", why: null }, "room is statfs against the floor; whole-target size never enters it");
  assert.deepEqual(json.trees.map(tree => [tree.name, tree.state, tree.task, tree.target_bytes]), [["1", "held", "fix/a", 24 * GB], ["2", "free", null, null]]);
  assert.deepEqual(json.trees.map(tree => tree.idle_ms), [0, 0], "both trees moved at NOW");
});


test('ordinary upkeep retains task and warm-target facts without kept-line noise',t=>{
  const {p,freedAt}=pool(t,3);
  p.take('fix/working');
  for(const name of ['2','3']){
    const tree=join(p.dir,name),target=join(tree,'target');mkdirSync(target);
    writeFileSync(join(target,'CACHEDIR.TAG'),'Signature: 8a477f597d28d172789f06886806bc55\n');
    for(const profile of ['nts-dev','clippy'] as const){const output=join(target,profile);mkdirSync(output);completeBuild(tree,profile,output);}
    mkdirSync(join(target,'unowned-scratch'));
    freedAt(name,5*DAY);
  }
  const pruned=p.prune({now:NOW}),kept=pruned.reclamation!.kept;
  assert.equal(kept.filter(row=>row.reason.startsWith('branch remains owned:')).length,1);
  assert.equal(kept.filter(row=>row.reason==='two warm free targets retained').length,2);
  assert.equal(kept.filter(row=>row.root.endsWith('/unowned-scratch')).length,2,'sibling inventory remains available to refusal reporting');
  assert.ok(kept.every(row=>row.routine));assert.deepEqual(pruneLines(pruned),[]);
});

for(const blocked of [false,true])test('take reclaims the oldest surplus Cargo profiles beside preserved evidence; blocked '+blocked,t=>{
  const f=pool(t,3),old=join(f.p.dir,'1');
  for(const [index,tree] of f.p.trees().entries()){
    for(const profile of ['nts-dev','clippy'] as const){const path=join(tree.path,'target',profile);mkdirSync(path,{recursive:true});completeBuild(tree.path,profile,path);}
    f.freedAt(tree.name,(3-index)*DAY);
  }
  const evidence=join(old,'target/unowned-scratch/evidence');mkdirSync(join(old,'target/unowned-scratch'));writeFileSync(evidence,'keep');
  // Removing the old tree's profile reaches the high watermark (64 GiB).
  const host={...f.p.capacity.host,disk:(path:string)=>({...f.p.capacity.host.disk(path),freeBytes:FLOOR-1+(existsSync(join(old,'target/nts-dev'))?0:26*GB)}),
    allocatedBytes:(path:string)=>path===join(old,'target/nts-dev')&&existsSync(path)?26*GB:0};
  const p=f.openPool(()=>{},{host,users:()=>[],reclamation:{services:[],ownership:()=>{if(blocked)throw Error('unit build-owner.service owns profile');}}});
  if(blocked){
    assert.throws(()=>p.take('919'),error=>{
      assert.ok(error instanceof PoolFull);
      for(const tree of f.p.trees())assert.ok(error.message.includes(tree.path),error.message);
      assert.match(error.message,/two warm free targets retained/);assert.match(error.message,/unowned-scratch/);assert.match(error.message,/build-owner.service/);
      return true;
    });
    assert.equal(p.trees().some(tree=>tree.branch==='919'),false);
  }else{
    const taken=p.take('919');assert.equal(taken.name,'2','a retained compatible warm tree is preferred');
    assert.equal(existsSync(join(old,'target/nts-dev')),false);
    for(const name of ['2','3'])assert.ok(existsSync(join(p.dir,name,'target/nts-dev')));
  }
  assert.equal(readFileSync(evidence,'utf8'),'keep');
});

test('a reclaimed free tree is taken and Cargo rebuilds its removed profile',t=>{
  const f=pool(t,0);
  f.s.commit({'.gitignore':'target/\nCargo.lock\n','Cargo.toml':'[package]\nname="reclaimed-free"\nversion="0.0.0"\nedition="2021"\n[profile.nts-dev]\ninherits="dev"\ndebug=0\n',
    'src/main.rs':'fn main() { println!("rebuilt free tree"); }\n'},'rebuild control');
  f.p.init(3);
  for(const [index,tree] of f.p.trees().entries()){
    for(const name of ['nts-dev','clippy'] as const){const path=join(tree.path,'target',name);mkdirSync(path,{recursive:true});completeBuild(tree.path,name,path);}
    f.freedAt(tree.name,(3-index)*DAY);
  }
  const old=join(f.p.dir,'1'),evidence=join(old,'target/unowned-scratch/evidence');
  mkdirSync(join(old,'target/unowned-scratch'));writeFileSync(evidence,'preserve');
  const artifact=join(old,'target/nts-dev/reclaimed-free');
  const build=()=>{
    assert.match(readFileSync(join(old,'src/main.rs'),'utf8'),/rebuilt free tree/);
    mkdirSync(join(old,'target/nts-dev'),{recursive:true});writeFileSync(artifact,'rebuilt free tree');
    completeBuild(old,'nts-dev',join(old,'target/nts-dev'));
  };
  build();assert.ok(existsSync(artifact));
  // Below the low watermark (52 GiB); the removal reaches the high one (64 GiB).
  const host={...f.p.capacity.host,disk:(path:string)=>({...f.p.capacity.host.disk(path),freeBytes:50*GB+(existsSync(join(old,'target/nts-dev'))?0:16*GB)}),allocatedBytes:(path:string)=>path===join(old,'target/nts-dev')&&existsSync(path)?16*GB:0};
  const p=f.openPool(()=>{},{host,users:()=>[],reclamation:{services:[],ownership:()=>{}}});
  const report=p.capacity.reclaim(p.dir)!;assert.ok(report.removed.some(row=>row.root===join(old,'target/nts-dev')),JSON.stringify(report));
  // Occupy the warm pair so the next task takes the reclaimed checkout.
  p.take('920');p.take('921');const taken=p.take('919');assert.equal(taken.path,old);
  p.capacity.admitSync(join(old,'target'),'the rebuild');
  assert.equal(existsSync(artifact),false);
  build();
  assert.equal(readFileSync(artifact,'utf8'),'rebuilt free tree');
  assert.equal(readFileSync(evidence,'utf8'),'preserve');
});

test('status names trash bytes and age in text and JSON without deleting it',t=>{
  const {p}=pool(t,0),entry=join(p.dir,DISK_TRASH,'unknown-entry');mkdirSync(entry,{recursive:true});
  writeFileSync(join(entry,'evidence'),'preserve unknown trash');
  const messages:string[]=[];t.mock.method(console,'log',(value:string)=>messages.push(value));
  assert.equal(reportPoolStatus(p,false,console,NOW),0);assert.match(messages.join('\n'),/disk trash: .*unknown-entry; unknown allocated bytes; age/);
  messages.length=0;assert.equal(reportPoolStatus(p,true,console,NOW),0);
  const json=JSON.parse(messages.join(''));assert.equal(json.trash[0].path,entry);assert.equal(json.trash[0].allocatedBytes,null);
  assert.equal(typeof json.trash[0].ageMs,'number');assert.ok(json.trash[0].diagnostic);
  assert.equal(readFileSync(join(entry,'evidence'),'utf8'),'preserve unknown trash');
});

// The production users rule: the pool's own registered run trees attribute an
// unreadable nts process through a supplied process observation, never a stub.
for(const known of [true,false])test('unreadable nts process '+(known?'owned by a registered tree':'without an owner')+' never hard-fails a take or the upkeep',t=>{
  let options:TreeProcessOptions;
  const owner=pool(t,2,{users:tree=>options ? treeUsers(tree,{...options,runTrees:registeredRunTrees(owner.p.folders,owner.s.checkouts.values().toArray())}) : []});
  const {s,p}=owner,f=observedProcess(owner),cgroups=join(f.root,'cgroups');
  options={...f.options,cgroups};
  const a=p.take('fix/owner'),tip=s.git(['rev-parse','HEAD'],a.path);
  s.git(['push','-q','origin','fix/owner'],a.path);
  writeFileSync(join(a.path,'left.txt'),'keep landed tree');assert.equal(p.release('fix/owner',tip).state,'kept');rmSync(join(a.path,'left.txt'));
  const group='/user.slice/user-1000.slice/user@1000.service/nts.slice/nts-rlandings.slice/nts-rlandings-r12345678.slice',scope=join(cgroups,group);mkdirSync(scope,{recursive:true});
  const info=statSync(scope),boot='11111111-1111-1111-1111-111111111111';
  mkdirSync(join(f.proc,'sys/kernel/random'),{recursive:true});writeFileSync(join(f.proc,'sys/kernel/random/boot_id'),boot);
  const runner=join(f.proc,'43');mkdirSync(runner);
  writeFileSync(join(runner,'status'),'Uid:\t'+Array<number>(4).fill(1000).join('\t')+'\n');
  writeFileSync(join(runner,'stat'),'43 (runner) '+['S',...Array<string>(18).fill('0'),'88'].join(' '));
  // Only a registered pool tree's receipt attributes the run.
  if(known){
    mkdirSync(join(a.path,'target'),{recursive:true});
    writeFileSync(join(a.path,'target/gate-scope-owner.json'),JSON.stringify({version:1,nonce:boot,boot,pid:43,start:'88',slice:'nts-rlandings-r12345678.slice',scope:{group,device:String(info.dev),inode:String(info.ino)}}));
  }
  writeFileSync(join(f.task,'cgroup'),'0::'+group+'/nts-test-inner-compiler-private.service\n');
  chmodSync(join(f.task,'fd'),0);
  try{
    const retry=(error:unknown)=>error instanceof PoolRetry&&poolExit(error)===75&&/unreadable process 42/.test(error.message);
    assert.equal(p.take('fix/other').name,known?'2':'3','an unattributed unreadable process keeps existing candidates');
    const kept=p.prune({now:NOW});
    assert.deepEqual(kept.released,[]);assert.deepEqual(kept.waiting.map(row=>row.tree.name),['1']);
    assert.match(kept.waiting[0]!.why,known?/pid 42 worker \(its owned gate run in .*nts-test-inner-compiler-private/:/unreadable process 42.*complete observation/);
    const status=p.statusTrees()[0]!;
    if(known)assert.equal(status.users[0]!.pid,42);else assert.match(status.ownershipError!,/unreadable process 42/);
    for(const discard of [false,true]){
      assert.throws(()=>p.give('fix/owner',{discard}),known?(error:unknown)=>error instanceof Error&&!(error instanceof PoolRetry)&&poolExit(error)===1&&/cannot reset.*pid 42/.test(error.message):retry);
      assert.equal(s.git(['rev-parse','HEAD'],a.path),tip,'refusal precedes checkout reset');
      assert.equal(s.git(['rev-parse','refs/heads/fix/owner']),tip,'refusal precedes local branch deletion');
      assert.equal(s.git(['rev-parse','refs/heads/fix/owner'],s.origin),tip,'refusal precedes remote branch deletion');
    }
  }finally{chmodSync(join(f.task,'fd'),0o700);}
  assert.equal(p.prune({now:NOW}).released.length,1,'only a complete idle observation permits reset');
});

test('registered run trees are the pool\'s own numbered trees Git lists',()=>{
  assert.deepEqual(registeredRunTrees({dir:'/p/pool'},[{path:'/p/main'},{path:'/p/pool/1'},{path:'/p/pool/12/'},{path:'/p/pool/x'},{path:'/p/pool/0'},{path:'/p/pool/2/sub'},{path:'/p/pool-other/3'},{path:'/p/pool'}]),
    ['/p/pool/1','/p/pool/12']);
  assert.deepEqual(registeredRunTrees({dir:'/p/pool',added:'/data/pool'},['/p/pool/100','/p/pool/101','/data/pool/100','/data/pool/101','/data/101'].map(path=>({path}))),
    ['/p/pool/100','/data/pool/101'],'a number belongs to one folder');
});

test('one tree whose use cannot be observed, or that a process uses, is kept with why while the upkeep resets the rest',t=>{
  const failing=new Set<string>(),used=new Set<string>();
  const users=(tree:string)=>{
    if(failing.has(tree))throw new TreeOwnershipUnavailable([Error('supplied unreadable process 42')]);
    return used.has(tree)?[{pid:7,command:'zsh',where:'its working directory'}]:[];
  };
  const {s,p}=pool(t,3,{users});
  const trees=['fix/a','fix/b','fix/c'].map(branch=>p.take(branch));
  const [a,b,c]=trees.map(tree=>tree.path) as [string,string,string];
  failing.add(a);used.add(b);
  const landed=trees.map(tree=>s.git(['rev-parse','HEAD'],tree.path));
  const failed=p.release('fix/a',landed[0]!),busy=p.release('fix/b',landed[1]!);
  assert.deepEqual([failed.state,busy.state],['kept','kept'],'a kept tree is never counted as reset');
  assert.match(failed.reason!,/^pool tree 1 stays on its branch: tree ownership keeps root: supplied unreadable process 42; the next upkeep resets it once a complete observation finds nothing uses it$/);
  assert.match(busy.reason!,/^pool tree 2 stays on its branch while pid 7 zsh \(its working directory\) still uses it/);
  assert.equal(p.release('fix/c',landed[2]!).state,'reset');
  assert.deepEqual(names(p),['1 landed fix/a','2 landed fix/b','3 free'],'both kept trees are marked landed for the upkeep');
  // A third landed tree, idle, beside the two the upkeep must keep.
  const d=p.take('fix/d');writeFileSync(join(d.path,'left.txt'),'kept by release');
  assert.equal(p.release('fix/d',s.git(['rev-parse','HEAD'],d.path)).state,'kept');rmSync(join(d.path,'left.txt'));
  const pruned=p.prune({now:NOW});
  assert.deepEqual(pruned.waiting.map(row=>`${row.tree.name}: ${row.why}`),[
    '1: tree ownership keeps root: supplied unreadable process 42; kept until a complete observation finds nothing uses it',
    '2: pid 7 zsh (its working directory) still uses it (a shell or editor with its working directory there counts too)']);
  assert.deepEqual(pruned.released.map(row=>row.tree.name),['3'],'the upkeep goes on past the trees it keeps');
  const status=p.statusTrees();
  assert.match(status[0]!.ownershipError!,/supplied unreadable process 42/);assert.deepEqual(status[1]!.users.map(user=>user.pid),[7]);
  assert.equal(statusJson(p.dir,p.measured(status),p.room(),NOW).trees[0]!.ownership_error,status[0]!.ownershipError);
  failing.clear();used.clear();
  assert.deepEqual(p.prune({now:NOW}).released.map(row=>row.tree.name),['1','2'],'kept now, reset once nothing uses it');
  assert.equal(p.landed().size,0);assert.equal(c,join(p.dir,'3'));void b;
});

test('upkeep keeps a checkout detached during reset and releases the next landed tree',t=>{
  let detachDuringObservation:(path:string)=>void=()=>{};
  const {p,s}=pool(t,2,{users:path=>{detachDuringObservation(path);return [];}});
  const first=p.take('1129'),second=p.take('1379');
  for(const tree of [first,second]){
    const left=join(tree.path,'left.txt');
    writeFileSync(left,'keep at release');
    assert.equal(p.release(tree.branch!,tree.head).state,'kept');
    rmSync(left);
  }
  const file=workerPresenceFile(first.path),presence=readFileSync(file,'utf8');
  detachDuringObservation=path=>{
    if(path!==first.path)return;
    detachDuringObservation=()=>{};
    s.git(['switch','-q','--detach',first.head],first.path);
  };
  const pruned=p.prune({now:NOW});
  assert.deepEqual(pruned.waiting.map(row=>row.tree.name),[first.name]);
  assert.match(pruned.waiting[0]!.why,/attached worker holds its detached checkout/);
  assert.deepEqual(pruned.released.map(row=>row.tree.name),[second.name]);
  assert.equal(s.git(['branch','--show-current'],first.path),'');
  assert.equal(readFileSync(file,'utf8'),presence);
  assert.equal(p.landed().get('1129'),first.head);
  s.git(['switch','-q','1129'],first.path);
  assert.deepEqual(p.prune({now:NOW}).released.map(row=>row.tree.name),[first.name]);
});

test('a defect in observing a tree, or an unreadable pool, is a hard error, never a retry',t=>{
  let defect=false;
  const {s,p}=pool(t,2,{users:()=>{if(defect)throw new TypeError('defect in the users rule');return [];}});
  const a=p.take('fix/a');writeFileSync(join(a.path,'left.txt'),'kept');
  assert.equal(p.release('fix/a',s.git(['rev-parse','HEAD'],a.path)).state,'kept');rmSync(join(a.path,'left.txt'));
  defect=true;
  const hard=(error:unknown)=>error instanceof TypeError&&poolExit(error)===1;
  assert.throws(()=>p.statusTrees(),hard);assert.throws(()=>p.prune({now:NOW}),hard);assert.throws(()=>p.give('fix/a'),hard);
  defect=false;
  chmodSync(p.dir,0o300);
  try{
    const unreadable=(error:unknown)=>(error as NodeJS.ErrnoException).code==='EACCES'&&!(error instanceof PoolRetry)&&poolExit(error)===1;
    assert.throws(()=>p.trees(),unreadable,'an unreadable pool directory is never an empty pool');
    assert.throws(()=>p.prune({now:NOW}),unreadable);
  }finally{chmodSync(p.dir,0o755);}
});
