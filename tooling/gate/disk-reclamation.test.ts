import { spawnTestUnit, startTestUnit, testUserManager } from "./test-unit.ts";
import assert from 'node:assert/strict';
import {test,type TestContext} from 'node:test';
import {chmodSync,existsSync,lstatSync,mkdirSync,readFileSync,readdirSync,renameSync,rmSync,symlinkSync,writeFileSync} from 'node:fs';
import {dirname,join} from 'node:path';
import {spawn} from 'node:child_process';
import {randomUUID} from 'node:crypto';
import {once} from 'node:events';
import {scratchRepo} from '../landing/scratch-repo.ts';
import {diskMount,hostObservations} from './host-observations.ts';
import {ownMemory} from './test-memory.ts';
import {buildGeneration,completeBuild} from './build-completion.ts';
import {DiskCapacity,RECLAIM_AGAIN_MS,type TemporaryDiskWait} from './disk-capacity.ts';
import {describeFullCheckDiskWait,waitReclaimer} from '../full-check/disk-wait.ts';
import {TemporaryAdmission} from './admission.ts';
import {COST_HISTORY_NAME,writeCostHistory} from './step-scheduling.ts';
import {reclaimDisk,orderReclamation,profileMarker,ProfileMarkerError,targetProfiles,diskTrash,DISK_TRASH,assertNoUnitUsers,assertUnitTreeUnused,observedReclaimOwnership,parseUnitTreeOwnership,type UnitTreeOwnership,type ReclaimOwnership,type ReclaimTarget} from './disk-reclamation.ts';
import {GateResource} from './gate-resource.ts';
import {acquire,processIdentity,withLock} from '../landing/lock.ts';
import {TreeOwned,assertNoProcessUsers,observeTreeProcesses,processCgroup} from '../landing/tree-users.ts';
import {spawnTest,TEST_HANG_MS,waitFor} from './test-wait.ts';
import {buildNonDumpable} from './non-dumpable-fixture.ts';
import {assignTestValues} from './test-environment.ts';
import {UserBusUnreachableError,UserManagerError} from './user-manager.ts';
import {generatedJavaScript} from './generated-javascript.ts';
import {Pool} from '../landing/pool.ts';
import {cargoSync} from './cargo.ts';
import {workerPresence,workerPresenceFile,writeWorkerPresence} from '../landing/pool-presence.ts';
import {DISK_CAPACITY} from './disk-capacity.ts';
import {durableRecord} from './durable-record.ts';
import {DiskState,DiskTransactions,type DiskTransaction} from './disk-transaction.ts';
import {copyModuleClosure} from './module-closure-fixture.ts';
import {pathToFileURL} from 'node:url';
import {declaredTargets,readKeep} from '../full-check/keep.ts';
import {withBuildLock} from '../conformance/pin.ts';
import {withBuildLock as sharedPinLock} from '../conformance/pin-lock.ts';
const GiB=2**30;
const cargoTag='Signature: 8a477f597d28d172789f06886806bc55\n';

test('a push into a scratch origin leaves no automatic Git maintenance',t=>{
  const s=scratchRepo(t,'disk-reclamation-git-maintenance');
  const trace=join(s.dir,'git-events.jsonl');
  const commit=s.commit({'value':'fixture update\n'},'update the scratch origin');
  s.env.GIT_TRACE2_EVENT=trace;
  s.git(['push','-q','origin','main']);

  const events=readFileSync(trace,'utf8').trim().split('\n').map(line=>JSON.parse(line) as {event:string;name?:string;argv?:string[]});
  assert.ok(events.some(row=>row.event==='cmd_name'&&row.name==='receive-pack'),'the trace observed the local receiver');
  assert.deepEqual(events.filter(row=>row.event==='child_start'&&row.argv?.some(arg=>arg==='maintenance'||arg==='gc')),[]);
  assert.equal(s.git(['rev-parse','main'],s.origin),commit);
  assert.equal(s.git(['config','--global','--get','maintenance.auto'],s.origin),'false');
  assert.equal(s.git(['config','--global','--get','gc.auto'],s.origin),'0');
});

test('a declared pin target takes its writer mutex outside the pool lock, or keeps a held target by name',t=>{
  assert.equal(withBuildLock,sharedPinLock,'pin writer and reclaimer export the same lock owner');
  const f=fixture(t),cache=join(f.s.dir,'cache'),keep=readKeep();f.setFree(0);
  const declared=declaredTargets(cache,{'nts-pins':keep['nts-pins']!})[0]!;
  mkdirSync(declared.tree,{recursive:true});writeFileSync(join(declared.tree,'Cargo.toml'),'[workspace]\n');
  const debug=join(declared.target,'debug');mkdirSync(debug,{recursive:true});writeFileSync(join(debug,'built'),'rebuildable');f.outputs.set(debug,16*GiB);
  const options={...f.options,services:[{...declared,service:true}],ownership:()=>{
    assert.ok(existsSync(declared.lock!.path),'same pin writer mutex is held');
    const pool=acquire(join(f.dir,'.lock'));assert.ok(pool,'pin mutex and ownership scans are outside pool transaction');pool.release();
  }};
  withBuildLock(()=>{
    const held=reclaimDisk(options);
    assert.deepEqual(held.removed,[]);assert.ok(existsSync(debug));
    assert.ok(held.kept.some(row=>row.root===debug&&row.reason.includes('pin tree is held by pid '+process.pid)),JSON.stringify(held));
  },{lock:declared.lock!.path,wait:0});
  const removed=reclaimDisk(options);
  assert.deepEqual(removed.removed.map(row=>row.root),[debug],JSON.stringify(removed));
  assert.ok(removed.removed[0]!.facts.includes('writer mutex held: '+declared.lock!.path));
  assert.equal(existsSync(declared.lock!.path),false);
});

test('pressure and ordinary idle upkeep keep two compatible free targets',t=>{
  for(const pressure of [true,false]){
    const f=fixture(t),trees=['1','2','3'].map(f.tree);trees.forEach(tree=>f.output(tree));
    if(!pressure)f.setFree(100*GiB);
    const report=reclaimDisk({...f.options,maintenance:{before:Infinity,keep:2}});
    assert.equal(trees.filter(tree=>existsSync(join(tree,'target'))).length,2,JSON.stringify(report));
    assert.equal(report.removed.filter(row=>row.kind==='free-build-output').length,1);
  }
});

for(const pressure of [false,true])for(const publishAt of ['planning','certification'] as const){
  test(`${pressure?'pressure':'hourly'} reclamation keeps a detached checkout attached at ${publishAt}`,t=>{
    const f=fixture(t),held=f.tree('1'),idle=f.tree('2');
    const heldOutput=f.output(held,'debug',16*GiB),idleOutput=f.output(idle,'debug',4*GiB);
    f.s.git(['switch','-q','-c','1129'],held);
    const attach=()=>writeWorkerPresence(held,'1129','attached',0);
    if(publishAt==='planning')attach();
    f.s.git(['switch','-q','--detach','HEAD'],held);
    if(!pressure)f.setFree(100*GiB);
    const inspected:string[]=[];
    const report=reclaimDisk({...f.options,...(pressure?{}:{maintenance:{before:Infinity,keep:2}}),ownership(tree){
      inspected.push(tree);
      if(tree===held&&publishAt==='certification')attach();
    }});
    assert.equal(report.triggered,pressure);
    assert.equal(inspected.includes(held),publishAt==='certification');
    assert.ok(report.kept.some(row=>row.reason.includes('detached checkout remains owned by an attached worker: 1129')),JSON.stringify(report));
    assert.ok(report.removed.some(row=>row.root===idleOutput),JSON.stringify(report));
    assert.ok(report.removed.every(row=>!row.root.startsWith(join(held,'target'))),JSON.stringify(report));
    assert.equal(readFileSync(join(heldOutput,'built'),'utf8'),'immutable artifact');
    assert.equal(f.s.git(['branch','--show-current'],held),'');
    assert.equal(workerPresence(held,'1129').state,'attached');
  });
}

test('every declared non-pool target offers obsolete debug, preserving its own current generation',t=>{
  const f=fixture(t),cache=join(f.s.dir,'cache');f.setFree(0);
  const keep=Object.fromEntries(Object.entries(readKeep()).filter(([,rule])=>rule.kind!=='pool'));
  const targets=declaredTargets(cache,keep);
  assert.ok(targets.some(row=>row.target===join(cache,'nts-gate/target')));
  assert.ok(targets.some(row=>row.target===join(cache,'nts-pins/target')));
  for(const {tree,target} of targets){
    mkdirSync(tree,{recursive:true});writeFileSync(join(tree,'Cargo.toml'),'[workspace]\n[profile.nts-dev]\ndebug=1\n');
    for(const profile of ['debug','nts-dev']){mkdirSync(join(target,profile),{recursive:true});writeFileSync(join(target,profile,'artifact'),'rebuildable');}
    completeBuild(tree,'nts-dev',join(target,'nts-dev'));
  }
  const report=reclaimDisk({...f.options,services:targets.map(row=>({...row,service:true}))});
  assert.deepEqual(report.removed.map(row=>row.root).sort(),targets.map(row=>join(row.target,'debug')).sort(),JSON.stringify(report));
  assert.ok(report.removed.every(row=>row.kind==='obsolete-profile'));
  for(const row of targets)assert.ok(existsSync(join(row.target,'nts-dev')),'current service generation differs from main');
});

for(const name of ['test-scratch','interop','accumulator-tests','interop-example'])test('free trees reclaim declared or legacy scratch: '+name,t=>{
  const f=fixture(t),tree=f.tree('1'),path=join(tree,'target',name);
  mkdirSync(path,{recursive:true});writeFileSync(join(path,'leftover'),'rebuildable scratch');
  mkdirSync(join(tree,'target/unowned-scratch'));writeFileSync(join(tree,'target/unowned-scratch/keep'),'unknown writer');
  const report=reclaimDisk(f.options);
  assert.deepEqual(report.removed.map(row=>[row.root,row.kind]),[[path,['test-scratch','interop'].includes(name)?'test-scratch':'legacy-scratch']],JSON.stringify(report));
  assert.equal(existsSync(path),false);assert.equal(readFileSync(join(tree,'target/unowned-scratch/keep'),'utf8'),'unknown writer');
  assert.equal(JSON.parse(readFileSync(join(f.dir,'.disk-reclaim.log'),'utf8')).kind,report.removed[0]!.kind);
});

for(const guard of ['branch','service','claim','unit','tracked','lock','replacement'])test('scratch retained at '+guard+' boundary',t=>{
  const f=fixture(t),tree=f.tree('1'),path=join(tree,'target/test-scratch');mkdirSync(path,{recursive:true});
  writeFileSync(join(path,'leftover'),'retained');
  if(guard==='branch')f.s.git(['switch','-q','-c','841-test'],tree);
  if(guard==='tracked')f.s.git(['add','-f','target/test-scratch/leftover'],tree);
  const lock=guard==='lock'?GateResource.tryAcquire(tree+'.lock'):null;
  try{
    const report=reclaimDisk({...f.options,
      ...(guard==='service'?{pool:{...f.options.pool,dir:join(f.s.dir,'unused')},services:[{tree,target:join(tree,'target'),service:true}]}:{}),
      protectedRoots:()=>guard==='claim'?[{root:tree,target:join(tree,'target')}]:[],
      ownership:()=>{
        if(guard==='unit')throw Error('unit scratch-reader.service owns root');
        if(guard==='replacement'){renameSync(path,join(f.s.dir,'saved'));mkdirSync(path);writeFileSync(join(path,'replacement'),'new owner');}
      }});
    assert.deepEqual(report.removed,[],JSON.stringify(report));assert.ok(existsSync(path));
  }finally{lock?.close();}
});

function fixture(t:TestContext){
  const s=scratchRepo(t,'disk-reclamation');
  s.commit({'.gitignore':'target/\nlocal/\nnode_modules\n/third_party/\n','Cargo.toml':'[workspace]\n[profile.nts-dev]\ndebug=0\n'},'build policy');
  // Reclamation order is a supplied fact, never the seconds fixture setup
  // happened to cross while the machine ran other checks.
  s.env.GIT_COMMITTER_DATE='@1000000000 +0000';
  const dir=join(s.dir,'pool');mkdirSync(dir);
  const env=ownMemory(join(s.dir,'observations'),{disk:{freeBytes:44*GiB,freeInodes:1000},wallClock:{kind:'fixed',now:1_800_000_000_000}});
  const original=hostObservations(env),outputs=new Map<string,number>();
  let initialFree=44*GiB;
  const allocated=(path:string)=>{
    if(existsSync(path))return true;
    const trash=join(dir,DISK_TRASH);
    if(!existsSync(trash))return false;
    return readdirSync(trash).some(name=>{
      const file=join(trash,name,'manifest.json');if(!existsSync(file))return false;
      const row=JSON.parse(readFileSync(file,'utf8')) as {removal:{root:string}};
      return (path===row.removal.root||path.startsWith(row.removal.root+'/'))&&existsSync(join(trash,name,'payload',path.slice(row.removal.root.length)));
    });
  };
  const free=()=>initialFree+[...outputs].filter(([path])=>!allocated(path)).reduce((sum,[,bytes])=>sum+bytes,0);
  const host={...original,disk:(path:string)=>({...original.disk(path),freeBytes:free()}),allocatedBytes:(path:string)=>[...outputs].filter(([root])=>existsSync(root)&&(root===path||root.startsWith(path+'/'))).reduce((sum,[,bytes])=>sum+bytes,0)};
  const tree=(name:string)=>{const path=join(dir,name);s.git(['worktree','add','-q','--detach',path,'main']);return path;};
  const output=(tree:string,name='nts-dev',bytes=4*GiB)=>{
    const target=join(tree,'target'),path=join(target,name);mkdirSync(path,{recursive:true});
    writeFileSync(join(target,'CACHEDIR.TAG'),cargoTag);writeFileSync(join(path,'built'),'immutable artifact');outputs.set(path,bytes);
    if(name==='nts-dev'||name==='clippy')completeBuild(tree,name,path);
    return path;
  };
  // Watermarks one and two 7 GiB builds above a 40 GiB floor.
  const options={pool:{dir,git:{root:s.root,env:s.env}},host,watermarks:{lowBytes:47*GiB,highBytes:54*GiB},
    freeBytes:free,changedAt:()=>host.wallNow(),protectedRoots:()=>[],services:[] as ReclaimTarget[],ownership:((_tree,_target)=>{}) as ReclaimOwnership};
  return {s,dir,env,host,tree,output,options,outputs,setFree:(bytes:number)=>{initialFree=bytes;}};
}

const fingerprintName='collector-fixture-0123456789abcdef';
const receiptName='bin-collector-fixture';
function taglessProfile(f:ReturnType<typeof fixture>,profile:string,bytes:number,
  locks:readonly string[]=['.cargo-lock','.cargo-build-lock','.cargo-artifact-lock']):string{
  const fingerprint=join(profile,'.fingerprint',fingerprintName);
  mkdirSync(fingerprint,{recursive:true});
  writeFileSync(join(fingerprint,receiptName),'da1dbf7a86cfed4b');
  writeFileSync(join(fingerprint,receiptName+'.json'),' {"rustc":1,"target":2,"profile":3,"deps":[]}');
  for(const lock of locks)writeFileSync(join(profile,lock),'');
  writeFileSync(join(profile,'collector-fixture'),'built executable');
  writeFileSync(join(profile,'collector-fixture.d'),'Cargo dep-info');
  f.outputs.set(profile,bytes);
  return profile;
}

test('below-floor proof reclaims tagless free and detached held Cargo output before waiting',t=>{
  const f=fixture(t),warm=[f.tree('1'),f.tree('2')],free=f.tree('3'),newer=f.tree('4'),older=f.tree('5'),attached=f.tree('6');
  warm.forEach(tree=>f.output(tree));
  taglessProfile(f,join(free,'target/release'),4*GiB,['.cargo-lock']);
  taglessProfile(f,join(newer,'target/nts-dev'),11*GiB);
  const oldProfile=taglessProfile(f,join(older,'target/release'),14*GiB);
  const attachedProfile=taglessProfile(f,join(attached,'target/release'),20*GiB);
  const history=join(older,'target/gate-costs'),memory=join(older,'target/memory');
  for(const root of [history,memory]){mkdirSync(root);writeFileSync(join(root,'keep'),'machine evidence');}
  for(const [tree,branch,at] of [[newer,'1612',20],[older,'1616',10],[attached,'1618',0]] as const){
    f.s.git(['switch','-q','-c',branch],tree);
    writeWorkerPresence(tree,branch,at?'detached':'attached',at);
  }
  f.setFree(35*GiB);
  const capacity=new DiskCapacity({env:f.s.env,host:f.host,pool:f.options.pool,reclamation:{services:[],ownership:f.options.ownership}});
  const admission=new TemporaryAdmission({path:join(f.s.dir,'capture'),context:{kind:'standalone'},host:f.host,capacity});
  const waits:string[]=[];
  try{
    const admitted=admission.attempt({what:'worker proof',report:line=>waits.push(line)});
    assert.ok(admitted,JSON.stringify({waits,recorded:capacity.diskWaits().map(row=>row.what)}));
    admitted.lease.release();
    assert.deepEqual(waits,[]);
    assert.deepEqual(capacity.diskWaits(),[]);
  }finally{admission.endWait();}
  const log=readFileSync(join(f.dir,'.disk-reclaim.log'),'utf8').trim().split('\n').map(line=>JSON.parse(line));
  assert.deepEqual(log.map(row=>[row.root,row.kind]),[[join(free,'target'),'free-build-output'],
    [oldProfile,'detached-build-output'],[join(newer,'target'),'detached-build-output']]);
  assert.equal(capacity.reading(f.dir).freeBytes,64*GiB);
  for(const tree of warm)assert.ok(existsSync(join(tree,'target/nts-dev')));
  assert.ok(existsSync(attachedProfile));
  for(const root of [history,memory])assert.equal(readFileSync(join(root,'keep'),'utf8'),'machine evidence');
  assert.equal(f.s.git(['branch','--show-current'],older),'1616');
  assert.equal(f.s.git(['branch','--show-current'],newer),'1612');
});

test('a tagless profile is Cargo output by receipts in either place Cargo writes them, or in both, and by nothing else',t=>{
  const unit='build/collector-fixture/0123456789abcdef/fingerprint';
  for(const [layout,removed] of [['.fingerprint',true],['build',true],['both',true],['neither',false],['linked unit',false]] as const){
    const f=fixture(t),tree=f.tree('1'),profile=taglessProfile(f,join(tree,'target/release'),16*GiB);
    const old=join(profile,'.fingerprint',fingerprintName),current=join(profile,unit);
    // Cargo's own folders, without a receipt in them.
    for(const name of ['deps','examples','incremental','build/collector-fixture/fedcba9876543210/out'])mkdirSync(join(profile,name),{recursive:true});
    if(layout==='build'||layout==='linked unit'){
      mkdirSync(dirname(current),{recursive:true});
      const outside=join(f.s.dir,'outside-receipts');
      renameSync(old,layout==='build'?current:outside);rmSync(dirname(old),{recursive:true});
      if(layout==='linked unit')symlinkSync(outside,current);
    }
    if(layout==='both'){
      mkdirSync(current,{recursive:true});
      for(const suffix of ['','.json'])writeFileSync(join(current,'bin-second'+suffix),readFileSync(join(old,receiptName+suffix)));
      writeFileSync(join(profile,'second'),'built by the other Cargo');
    }
    if(layout==='neither')rmSync(old,{recursive:true});
    const report=reclaimDisk(f.options);
    assert.equal(existsSync(profile),!removed,layout+': '+JSON.stringify(report));
    if(!removed)assert.match(report.kept.find(row=>row.root===profile)?.reason??'',/no proven Cargo profile layout/);
  }
});

for(const guard of ['missing lock','linked lock','linked fingerprint','mounted fingerprint','empty fingerprint','missing receipt','unknown profile file','changed profile','lock removed before detach'] as const){
  test('tagless Cargo profile is retained with '+guard,t=>{
    const f=fixture(t),tree=f.tree('1'),profile=taglessProfile(f,join(tree,'target/release'),16*GiB,
      guard==='missing lock'?[]:undefined);
    const fingerprint=join(profile,'.fingerprint'),receipt=join(fingerprint,fingerprintName,receiptName),lock=join(profile,'.cargo-lock');
    if(guard==='linked lock'){
      const outside=join(f.s.dir,'outside-lock');writeFileSync(outside,'');rmSync(lock);symlinkSync(outside,lock);
    }
    if(guard==='linked fingerprint'){
      const outside=join(f.s.dir,'outside-fingerprint');renameSync(fingerprint,outside);symlinkSync(outside,fingerprint);
    }
    if(guard==='empty fingerprint')rmSync(join(fingerprint,fingerprintName),{recursive:true});
    if(guard==='missing receipt')rmSync(receipt);
    if(guard==='unknown profile file')writeFileSync(join(profile,'evidence.hir'),'keep this');
    const host=guard==='mounted fingerprint'?{...f.host,disk:(path:string)=>{
      const disk=f.host.disk(path),inside=path===fingerprint||path.startsWith(fingerprint+'/');
      return {...disk,mountIdentity:{device:inside?'2':'1',id:inside?'2':'1',aliases:[disk.mount],
        descendants:fingerprint.startsWith(path+'/')?[fingerprint]:[]}};
    }}:f.host;
    const report=reclaimDisk({...f.options,host,ownership:()=>{
      if(guard==='changed profile')writeFileSync(join(profile,'evidence.hir'),'appeared while observing owners');
      if(guard==='lock removed before detach')rmSync(lock);
    }});
    assert.deepEqual(report.removed,[],JSON.stringify(report));
    assert.ok(existsSync(profile));
    if(guard==='changed profile')assert.equal(readFileSync(join(profile,'evidence.hir'),'utf8'),'appeared while observing owners');
    if(guard==='lock removed before detach')assert.equal(existsSync(lock),false);
  });
}

for(const [layout,removal] of [
  ['Cargo metadata only','cache'],
  ['nested history','debug'],
  ['nested history on a mounted target','debug'],
  ['unknown wrapper file','debug'],
  ['missing nested tag',null],
  ['missing debug lock',null],
  ['history appears before detach',null],
] as const){
  test(`markerless Clippy cache with ${layout} ${removal?'offers '+removal+' output':'is retained'}`,t=>{
    const f=fixture(t),tree=f.tree('1'),target=join(tree,'target'),cache=join(target,'clippy');
    f.s.git(['switch','-q','-c','1619'],tree);
    writeWorkerPresence(tree,'1619','detached',10);
    const debug=taglessProfile(f,join(cache,'debug'),16*GiB,
      layout==='missing debug lock'?['.cargo-build-lock']:['.cargo-lock','.cargo-build-lock']);
    if(layout!=='missing nested tag')writeFileSync(join(cache,'CACHEDIR.TAG'),cargoTag);
    const history=join(cache,'gate-costs',COST_HISTORY_NAME);
    let historyBytes:string|undefined;
    const recordHistory=()=>{
      assert.equal(writeCostHistory(history,{jobs:[{key:'inner-clippy',peak:4096}]}),undefined);
      historyBytes=readFileSync(history,'utf8');
    };
    if(layout.startsWith('nested history'))recordHistory();
    if(layout==='unknown wrapper file')writeFileSync(join(cache,'evidence.hir'),'keep this');
    const outer=join(tree,'target/gate-costs');mkdirSync(outer);writeFileSync(join(outer,'keep'),'machine evidence');
    assert.equal(existsSync(join(tree,'target/CACHEDIR.TAG')),false);
    assert.equal(existsSync(join(cache,'.nts-complete.json')),false);
    f.setFree(35*GiB);
    const host=layout==='nested history on a mounted target'?{...f.host,disk:(path:string)=>{
      const disk=f.host.disk(path),inside=path===target||path.startsWith(target+'/');
      const mount=inside?target:disk.mount;
      return {...disk,mount,mountIdentity:{device:inside?'2':'1',id:inside?'2':'1',aliases:[mount],
        descendants:target.startsWith(path+'/')?[target]:[]}};
    }}:f.host;
    const report=reclaimDisk({...f.options,host,disk:host.disk(cache),ownership:()=>{if(layout==='history appears before detach')recordHistory();}});
    const root=removal==='cache'?cache:debug;
    assert.deepEqual(report.removed.map(row=>[row.root,row.kind,row.task]),removal?[[root,'detached-build-output','1619']]:[],JSON.stringify(report));
    assert.equal(existsSync(debug),removal===null);
    assert.equal(existsSync(cache),removal!=='cache');
    if(layout.startsWith('nested history')||layout==='history appears before detach'){
      assert.ok(historyBytes);
      assert.equal(readFileSync(history,'utf8'),historyBytes);
      assert.ok(lstatSync(history+'.lock').isFile());
    }
    if(layout==='unknown wrapper file')assert.equal(readFileSync(join(cache,'evidence.hir'),'utf8'),'keep this');
    assert.equal(readFileSync(join(outer,'keep'),'utf8'),'machine evidence');
    assert.equal(f.s.git(['branch','--show-current'],tree),'1619');
  });
}

test('pressure and trash recovery use the requested device and the actual bind mount', {skip:process.platform!=='linux'},t=>{
  const f=fixture(t),volume=join(f.s.dir,'volume'),rootTarget=join(f.s.dir,'landing-target'),dataTarget=join(f.s.dir,'full-target');
  for(const path of [volume,rootTarget,dataTarget])mkdirSync(path);
  const source=generatedJavaScript(`
import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {existsSync,mkdirSync,renameSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {hostObservations} from ${JSON.stringify(new URL('./host-observations.ts',import.meta.url).href)};
import {DiskCapacity} from ${JSON.stringify(new URL('./disk-capacity.ts',import.meta.url).href)};
import {diskTrash,reclaimDisk} from ${JSON.stringify(new URL('./disk-reclamation.ts',import.meta.url).href)};
const [poolPath,volume,rootTarget,dataTarget]=process.argv.slice(1);
const pool=${JSON.stringify(f.options.pool)},disk=hostObservations({}).disk,host={...hostObservations(),disk};
const blockedTarget=join(dataTarget,'blocked');
const services=[rootTarget,dataTarget,blockedTarget].map(target=>({tree:pool.git.root,target,service:true}));
const freeTree=join(poolPath,'1'),poolTarget=join(freeTree,'target');
execFileSync('git',['--no-optional-locks','worktree','add','-q','--detach',freeTree,'main'],{cwd:pool.git.root,env:pool.git.env});
const obsolete=target=>{
  const debug=join(target,'debug');
  mkdirSync(debug,{recursive:true});
  writeFileSync(join(debug,'built'),'obsolete output');
  return debug;
};
for(const {target} of services)obsolete(target);
const poolDebug=obsolete(poolTarget);
assert.equal(disk(poolPath).mountIdentity.device,disk(dataTarget).mountIdentity.device);
assert.notEqual(disk(poolPath).mountIdentity.id,disk(dataTarget).mountIdentity.id);
assert.throws(()=>renameSync(join(dataTarget,'debug'),join(poolPath,'debug')),{code:'EXDEV'});
const capacityOptions={pool,host,reclamation:{services,ownership:()=>{}},floors:[
  {mount:'/',floorBytes:40,lowBytes:52,highBytes:64},
  {mount:volume,floorBytes:80,lowBytes:90,highBytes:100},
]};
const capacity=new DiskCapacity(capacityOptions);
const alias=capacity.reading(join(dataTarget,'missing'));
assert.equal(alias.mount,dataTarget);
assert.equal(alias.floorBytes,80);
assert.equal(capacity.reading(rootTarget).floorBytes,40);
const options={pool,services,host,watermarks:{lowBytes:52,highBytes:64},freeBytes:()=>1,protectedRoots:()=>[],ownership:()=>{}};
const root=reclaimDisk({...options,disk:disk(rootTarget)});
assert.deepEqual(root.removed.map(row=>row.root),[join(rootTarget,'debug')],JSON.stringify(root));
assert.ok(existsSync(join(dataTarget,'debug')));
assert.ok(existsSync(join(poolDebug,'built')),'root pressure preserves pool output on the data device');
const rootDebug=obsolete(rootTarget);
const interrupted=reclaimDisk({...options,disk:disk(dataTarget),removePayload:(payload,_kind,remove)=>{
  if(payload.startsWith(join(dataTarget,'.disk-trash')+'/'))throw Error('drain interrupted');
  remove();
}});
assert.deepEqual(interrupted.removed.map(row=>row.root),[poolDebug],JSON.stringify(interrupted));
assert.ok(existsSync(join(rootDebug,'built')),'data pressure preserves root service output');
assert.ok(interrupted.kept.some(row=>row.root===join(blockedTarget,'debug')&&row.reason.includes('nested mount')),JSON.stringify(interrupted));
assert.ok(existsSync(join(blockedTarget,'debug','built')));
assert.equal(diskTrash({dir:poolPath},0).length,0);
const [entry]=diskTrash({dir:poolPath},0,services);
assert.ok(entry.path.startsWith(join(dataTarget,'.disk-trash')+'/'));
assert.ok(existsSync(join(entry.path,'payload','built')));
assert.equal(existsSync(join(dataTarget,'debug')),false);
const resumed=reclaimDisk({...options,disk:disk(dataTarget),freeBytes:()=>100});
assert.deepEqual(resumed.removed.map(row=>row.root),[join(dataTarget,'debug')],JSON.stringify(resumed));
assert.deepEqual(diskTrash({dir:poolPath},0,services),[]);
assert.ok(existsSync(rootDebug),'data recovery leaves the root candidate alone too');

const freshPoolDebug=obsolete(poolTarget),freshDataDebug=obsolete(dataTarget);
const rootDevice=disk(rootTarget).mountIdentity.device;
const upkeepHost={...host,disk:path=>{
  const observed=disk(path);
  return {...observed,freeBytes:observed.mountIdentity.device===rootDevice?45:300};
}};
const upkeep=new DiskCapacity({...capacityOptions,host:upkeepHost}).upkeep({before:0,keep:2});
assert.deepEqual(upkeep.removed.map(row=>row.root),[rootDebug],JSON.stringify(upkeep));
assert.ok(existsSync(freshPoolDebug),'roomy pool keeps its recent output');
assert.ok(existsSync(freshDataDebug),'roomy data device keeps its recent service output');
`);
  const shell=[
    'mount -t tmpfs tmpfs "$2"',
    'mkdir -p "$2/pool" "$2/target/blocked/debug/keepers" "$2/unused"',
    'mount --bind "$2/pool" "$1"',
    'mount --bind "$2/target" "$4"',
    'mount --bind "$2/unused" "$4/blocked/debug/keepers"',
    'exec "$5" --input-type=module -e "$6" "$1" "$2" "$3" "$4"',
  ].join('\n');
  const result=spawnTest('unshare',['--user','--map-root-user','--mount','--propagation','private','sh','-eu','-c',shell,
    'bind-test',f.dir,volume,rootTarget,dataTarget,process.execPath,source],{env:{...f.s.env,...f.env},encoding:'utf8'});
  assert.equal(result.status,0,result.stderr);
});

test('trees in a folder on a second disk are reclaimed there, output and checkout, through that folder\'s own trash', {skip:process.platform!=='linux'},t=>{
  const f=fixture(t),volume=join(f.s.dir,'volume');mkdirSync(volume);
  const source=generatedJavaScript(`
import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {existsSync,mkdirSync,rmSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {hostObservations} from ${JSON.stringify(new URL('./host-observations.ts',import.meta.url).href)};
import {reclaimDisk} from ${JSON.stringify(new URL('./disk-reclamation.ts',import.meta.url).href)};
import {NEW_TREES,poolAt} from ${JSON.stringify(new URL('./pool-folders.ts',import.meta.url).href)};
const [home,volume]=process.argv.slice(1),added=join(volume,'pool');
mkdirSync(added);writeFileSync(join(home,NEW_TREES),added);
const git=${JSON.stringify(f.options.pool.git)},pool={...poolAt(home),git};
const host={...hostObservations(),disk:hostObservations({}).disk},disk=host.disk;
const trees=[join(home,'1'),join(added,'101')];
const build=tree=>{const debug=join(tree,'target','debug');mkdirSync(debug,{recursive:true});writeFileSync(join(debug,'built'),'output');return debug;};
for(const tree of trees)execFileSync('git',['--no-optional-locks','worktree','add','-q','--detach',tree,'main'],{cwd:git.root,env:git.env});
const [atHome,there]=trees.map(build);
assert.notEqual(disk(home).mountIdentity.id,disk(added).mountIdentity.id);
const trash=[];
const reclaim=path=>reclaimDisk({pool,services:[],host,disk:disk(path),watermarks:{lowBytes:52,highBytes:64},freeBytes:()=>1,protectedRoots:()=>[],ownership:()=>{},
  removePayload:(payload,_kind,remove)=>{trash.push(payload);remove();}});
const output=reclaim(added);
assert.deepEqual(output.removed.map(row=>row.root),[there],JSON.stringify(output));
rmSync(join(trees[1],'target'),{recursive:true});
const checkout=reclaim(added);
assert.deepEqual(checkout.removed.map(row=>[row.root,row.kind]),[[trees[1],'unbuilt-checkout']],JSON.stringify(checkout));
assert.ok(trash.length===2&&trash.every(path=>path.startsWith(join(added,'.disk-trash')+'/')),trash.join());
assert.ok(existsSync(atHome),'the home is another disk');
assert.deepEqual(reclaim(home).removed.map(row=>row.root),[atHome]);
`);
  const result=spawnTest('unshare',['--user','--map-root-user','--mount','--propagation','private','sh','-eu','-c',
    'mount -t tmpfs tmpfs "$2"; exec "$3" --input-type=module -e "$4" "$1" "$2"','added-folder-test',f.dir,volume,process.execPath,source],
    {env:{...f.s.env,...f.env},encoding:'utf8'});
  assert.equal(result.status,0,result.stderr);
});

test('upkeep discovers an isolated short device and recovers its mounted pool output there',t=>{
  const f=fixture(t),rootTree=f.tree('1'),dataTree=f.tree('2');
  const rootOutput=f.output(rootTree,'debug'),dataOutput=f.output(dataTree,'debug');
  const data=join(f.s.dir,'data'),target=join(dataTree,'target');
  const mixed=f.output(dataTree,'nts-dev'),nested=join(mixed,'root-mount');
  mkdirSync(nested);writeFileSync(join(nested,'keeper'),'root data');
  const mounts=`1 0 8:1 / / rw - ext4 root rw\n2 1 8:2 / ${data} rw - ext4 data rw\n`+
    `3 1 8:2 /target ${target} rw - ext4 data rw\n4 3 8:1 /keeper ${nested} rw - ext4 root rw`;
  const under=(path:string,root:string)=>path===root||path.startsWith(root+'/');
  let rootFree=90*GiB,dataFree=45*GiB;
  const disk=(path:string)=>{
    const onData=(under(path,data)||under(path,target))&&!under(path,nested);
    return {...diskMount(path,onData?'8:2':'8:1',mounts),freeBytes:onData?dataFree:rootFree,freeInodes:1000};
  };
  const host={...f.host,disk};
  const floors=['/',data].map(mount=>({mount,floorBytes:40*GiB,lowBytes:52*GiB,highBytes:64*GiB}));
  const capacity=new DiskCapacity({pool:f.options.pool,host,floors,reclamation:{services:[],ownership:()=>{}}});
  assert.deepEqual(capacity.filesystems().map(row=>[row.mount,row.device,row.freeBytes]),[['/','8:1',rootFree],[data,'8:2',dataFree]]);
  const upkeep=capacity.upkeep({before:0,keep:2});
  assert.deepEqual(upkeep.removed.map(row=>row.root),[dataOutput],JSON.stringify(upkeep));
  assert.ok(existsSync(rootOutput),'a short data device keeps the root output');
  assert.ok(upkeep.kept.some(row=>row.root===mixed&&row.reason.includes('nested mount')),JSON.stringify(upkeep));
  assert.equal(readFileSync(join(nested,'keeper'),'utf8'),'root data');

  f.output(dataTree,'debug');
  const interrupted=reclaimDisk({...f.options,host,disk:disk(data),freeBytes:()=>dataFree,removePayload:()=>{throw Error('interrupted drain');}});
  assert.deepEqual(interrupted.removed,[],JSON.stringify(interrupted));
  const [entry]=capacity.trash();
  assert.ok(entry&&entry.path.startsWith(join(target,DISK_TRASH)+'/'));
  assert.ok(existsSync(join(entry.path,'payload','built')));
  rootFree=45*GiB;
  assert.deepEqual(capacity.reclaim('/')!.removed.map(row=>row.root),[rootOutput,join(rootTree,'target')]);
  assert.ok(existsSync(join(entry.path,'payload','built')),'root pressure leaves data trash alone');
  dataFree=90*GiB;
  assert.deepEqual(capacity.reclaim(data)!.removed.map(row=>row.root),[dataOutput]);
  assert.deepEqual(capacity.trash(),[],'the original device recovers its own detached payload');
});

test('a full-check wait on the second device has main reclaim that device\'s declared service target, paced, and a wait on / reclaims only /',t=>{
  // On /mnt/nts-data the approved kind is an obsolete profile in a keep.json-declared service target (the full check's).
  const f=fixture(t),data=join(f.s.dir,'data'),dataTarget=join(data,'nts-full-check','target'),rootTarget=join(f.s.dir,'nts-landing','target');
  const services:ReclaimTarget[]=[rootTarget,dataTarget].map(target=>({tree:f.s.root,target,service:true}));
  const obsolete=(target:string)=>{
    const debug=join(target,'debug');
    mkdirSync(debug,{recursive:true});writeFileSync(join(debug,'built'),'obsolete output');f.outputs.set(debug,4*GiB);
    return debug;
  };
  const rootDebug=obsolete(rootTarget),dataDebug=obsolete(dataTarget);
  const mounts=`1 0 8:1 / / rw - ext4 root rw\n2 1 8:6 / ${data} rw - ext4 data rw`;
  const under=(path:string,root:string)=>path===root||path.startsWith(root+'/');
  let rootFree=58*GiB,dataFree=36*GiB,now=0;
  const disk=(path:string)=>{
    const onData=under(path,data);
    return {...diskMount(path,onData?'8:6':'8:1',mounts),freeBytes:onData?dataFree:rootFree,freeInodes:1000};
  };
  const host={...f.host,disk,now:()=>now};
  const floors=['/',data].map(mount=>({mount,floorBytes:40*GiB,lowBytes:52*GiB,highBytes:64*GiB}));
  const capacity=new DiskCapacity({pool:f.options.pool,host,floors,reclamation:{services,ownership:()=>{}}});
  const lines:string[]=[];
  const reclaim=waitReclaimer(()=>capacity,host,line=>lines.push(line));
  const wait=(path:string,anchor:string):TemporaryDiskWait=>({id:randomUUID(),pid:1,identity:'1',cgroup:'/run',path,bytes:0,what:'the release build',
    since:new Date(0).toISOString(),freeBytes:0,floorBytes:40*GiB,holders:[],anchor,device:anchor===data?'8:6':'8:1',mount:anchor});
  const onData=wait(join(dataTarget,'release'),data);
  // The anchor the wait names is the one the capacity reads for its path.
  assert.equal(capacity.reading(onData.path).anchor,data);
  const first=reclaim(onData,data);
  assert.deepEqual(first?.removed.map(row=>[row.root,row.kind]),[[dataDebug,'obsolete-profile']],JSON.stringify(first));
  assert.ok(existsSync(rootDebug),'a wait on the data device leaves / alone');
  assert.match(lines.join('\n'),new RegExp(`full check disk reclamation on ${data} for the release build:\nDisk reclamation:\nremoved ${dataDebug}: obsolete-profile; `));
  assert.match(describeFullCheckDiskWait({...onData,reclamation:first}),/; reclaimed 4\.0 GiB in 1 removal\(s\) at /);
  // Paced: the same filesystem reclaims again only after RECLAIM_AGAIN_MS.
  obsolete(dataTarget);
  assert.equal(reclaim(onData,data),undefined);
  assert.ok(existsSync(dataDebug));
  now+=RECLAIM_AGAIN_MS;
  assert.deepEqual(reclaim(onData,data)?.removed.map(row=>row.root),[dataDebug]);
  // Control: a wait on / reclaims / as today, and nothing of the data device.
  rootFree=36*GiB;
  const kept=obsolete(dataTarget);
  const control=reclaim(wait(join(rootTarget,'release'),'/'),'/');
  assert.deepEqual(control?.removed.map(row=>[row.root,row.kind]),[[rootDebug,'obsolete-profile']],JSON.stringify(control));
  assert.ok(existsSync(kept));
});

test('a second process completes admission before the reclaimer leaves its ownership barrier',t=>{
  const f=fixture(t),tree=f.tree('1');f.output(tree,'debug',16*GiB);
  let now=0,entered=0;const rows:DiskTransaction[]=[],events:string[]=[];
  const host={...f.host,now:()=>now};
  const state=new DiskState(new DiskTransactions(join(f.dir,'.lock'),host,row=>rows.push(row)));
  durableRecord(f.env[DISK_CAPACITY]!,{version:1,pool:{dir:f.dir,root:f.s.root}});
  const target=join(f.s.dir,'independent','target');
  const source=generatedJavaScript(`
import {DiskCapacity} from ${JSON.stringify(new URL('./disk-capacity.ts',import.meta.url).href)};
const capacity=new DiskCapacity();
capacity.admitSync(${JSON.stringify(target)},'an independent build');
process.stdout.write('admission-published');`);
  const report=reclaimDisk({...f.options,host,state,ownership:()=>{
    now+=45_000;
    if(entered++)return;
    events.push('ownership-entered');
    // The parent cannot finish this barrier until the child has published and
    // been admitted. No scheduler deadline decides the test.
    const child=spawnTest(process.execPath,['--input-type=module','-e',source],{env:{...f.s.env,...f.env},encoding:'utf8'});
    assert.equal(child.status,0,child.stderr);assert.equal(child.stdout,'admission-published');
    events.push('admission-published','ownership-released');
  }});
  assert.deepEqual(events,['ownership-entered','admission-published','ownership-released']);
  assert.equal(report.removed.length,1,JSON.stringify(report));
  assert.equal(report.maxLockHeldMs,0);assert.ok(rows.length>0);assert.equal(Math.max(...rows.map(row=>row.lockHeldMs)),0);
});

test('allocation and ownership scans use only the tree fence, and a replaced target is retained',t=>{
  const f=fixture(t),tree=f.tree('1'),profile=f.output(tree,'debug',16*GiB),saved=join(f.s.dir,'original-output');
  let scans=0;
  const available=()=>{const lock=acquire(join(f.dir,'.lock'));assert.ok(lock,'slow work does not own the pool lock');lock.release();};
  const report=reclaimDisk({...f.options,host:{...f.host,allocatedBytes:path=>{available();scans++;return f.host.allocatedBytes(path);}},ownership:()=>{
    available();renameSync(profile,saved);mkdirSync(profile);writeFileSync(join(profile,'user-data'),'retained');
  }});
  assert.ok(scans>0);assert.deepEqual(report.removed,[]);
  assert.equal(readFileSync(join(profile,'user-data'),'utf8'),'retained');
  assert.ok(existsSync(saved));assert.match(report.kept.map(row=>row.reason).join('\n'),/identity changed/);
});

test('a legacy Git move after preparation cancels before the atomic detach',t=>{
  const f=fixture(t),tree=f.tree('1'),profile=f.output(tree,'debug',16*GiB),moved=join(f.s.dir,'moved');
  const state=new DiskState(new DiskTransactions(join(f.dir,'.lock'),f.host)),run=state.transactions.run.bind(state.transactions);
  let changed=false;
  state.transactions.run=(operation,path,body,wait,options)=>{
    if(operation==='reclaim-detach-publish'&&!changed){
      changed=true;const generation=state.read().generation;
      withLock(join(f.dir,'.lock'),()=>f.s.git(['worktree','move','--',tree,moved]));
      f.outputs.delete(profile);f.outputs.set(join(moved,'target/debug'),16*GiB);
      assert.equal(state.read().generation,generation);
    }
    return run(operation,path,body,wait,options);
  };
  const report=reclaimDisk({...f.options,state});
  assert.equal(changed,true);assert.deepEqual(report.removed,[]);
  assert.equal(readFileSync(join(moved,'target/debug/built'),'utf8'),'immutable artifact');
});

test('a build admitted after the detach gets a fresh target outside the drainer grant',t=>{
  const f=fixture(t),tree=f.tree('1'),profile=f.output(tree,'debug',16*GiB);
  const capacity=new DiskCapacity({env:f.env,host:f.host,pool:f.options.pool,reclamation:{services:[],ownership:()=>{}}});
  let release:(()=>void)|undefined;
  const report=reclaimDisk({...f.options,removePayload:(payload,_kind,remove)=>{
    const lock=acquire(join(f.dir,'.lock'));assert.ok(lock);lock.release();
    assert.equal(existsSync(profile),false,'detach committed before the new admission');
    f.outputs.delete(profile);f.outputs.set(payload,16*GiB);
    capacity.admitSync(profile,'a new build');release=()=>{};
    mkdirSync(join(profile,'clippy'),{recursive:true});writeFileSync(join(profile,'clippy','new-build'),'new owner');
    assert.equal(readFileSync(join(payload,'built'),'utf8'),'immutable artifact');remove();
  }});
  try{
    assert.deepEqual(report.removed.map(row=>row.root),[profile]);
    assert.equal(readFileSync(join(profile,'clippy','new-build'),'utf8'),'new owner');
  }finally{release?.();}
});

test('a crash between rename and the detach record repairs bounded checkout links and drains only its payload',t=>{
  const f=fixture(t),tree=f.tree('1'),stage=join(f.s.dir,'crash-stage');
  copyModuleClosure(['tooling/gate/disk-reclamation.ts'],stage);
  const file=join(stage,'tooling/gate/disk-reclamation.ts'),source=readFileSync(file,'utf8');
  assert.equal(source.split('renameSync(root,payload);').length,2,'one atomic detach commit point');
  writeFileSync(file,source.replace('renameSync(root,payload);','renameSync(root,payload);process.exit(79);'));
  const script=generatedJavaScript(`
import {reclaimDisk} from ${JSON.stringify(pathToFileURL(join(stage,'tooling/gate/disk-reclamation.ts')).href)};
import {hostObservations} from ${JSON.stringify(new URL('./host-observations.ts',import.meta.url).href)};
const host=hostObservations();
reclaimDisk({pool:${JSON.stringify(f.options.pool)},host,watermarks:{lowBytes:47*2**30,highBytes:54*2**30},freeBytes:()=>44*2**30,protectedRoots:()=>[],services:[],ownership:()=>{}});`);
  const child=spawnTest(process.execPath,['--input-type=module','-e',script],{env:{...f.s.env,...f.env},encoding:'utf8'});
  assert.equal(child.status,79,child.stderr);assert.equal(existsSync(tree),false);
  const [entry]=diskTrash({dir:f.dir},f.host.wallNow());assert.ok(entry);assert.ok(existsSync(join(entry.path,'payload','Cargo.toml')));
  const report=reclaimDisk(f.options);
  assert.deepEqual(report.removed.map(row=>[row.root,row.kind]),[[tree,'unbuilt-checkout']],JSON.stringify(report));
  assert.deepEqual(diskTrash({dir:f.dir},f.host.wallNow()),[]);
  assert.equal(f.s.git(['worktree','list','--porcelain']).includes(entry.path),false,'Git retired the repaired payload registration');
});

test('ignored author data appearing during ownership inspection keeps an unbuilt checkout',t=>{
  const f=fixture(t),tree=f.tree('1');
  const report=reclaimDisk({...f.options,ownership:()=>{
    mkdirSync(join(tree,'local'));writeFileSync(join(tree,'local','notes'),'author data');
  }});
  assert.deepEqual(report.removed,[]);assert.equal(readFileSync(join(tree,'local','notes'),'utf8'),'author data');
  assert.match(report.kept.map(row=>row.reason).join('\n'),/ignored local data/);
});

test('a service profile completed during ownership inspection is retained',t=>{
  const f=fixture(t),tree=join(f.s.dir,'service');mkdirSync(tree);
  writeFileSync(join(tree,'Cargo.toml'),'[workspace]\n[profile.nts-dev]\ndebug=0\n');
  const profile=f.output(tree,'clippy',16*GiB);
  writeFileSync(join(profile,'.nts-complete.json'),JSON.stringify({version:1,generation:'0'.repeat(64)}));
  const report=reclaimDisk({...f.options,services:[{tree,target:join(tree,'target'),service:true}],ownership:()=>completeBuild(tree,'clippy',profile)});
  assert.deepEqual(report.removed,[]);assert.ok(existsSync(profile));
  assert.match(report.kept.map(row=>row.reason).join('\n'),/no longer obsolete/);
});

test('a service intent fences output beside the checkout, including its parent target',t=>{
  const f=fixture(t),tree=join(f.s.dir,'service'),target=join(f.s.dir,'external-target');mkdirSync(tree);
  writeFileSync(join(tree,'Cargo.toml'),'[workspace]\n');
  const old=f.output(tree,'debug',16*GiB),profile=join(target,'debug');
  renameSync(join(tree,'target'),target);f.outputs.delete(old);f.outputs.set(profile,16*GiB);
  const capacity=new DiskCapacity({env:f.s.env,host:f.host,pool:f.options.pool,reclamation:{services:[],ownership:()=>{}}});
  let fenced=false,inspections=0;
  const report=reclaimDisk({...f.options,services:[{tree,target,service:true}],ownership:()=>{
    assert.equal(++inspections,1,'a refused admission only observes the trash and cannot invalidate its owner');
    const intent=capacity.fencedBy(target);
    assert.ok(intent);assert.equal(intent.operation,'reclaim');assert.equal(intent.root,profile);fenced=true;
  }});
  assert.equal(fenced,true);assert.deepEqual(report.removed.map(row=>row.root),[profile],JSON.stringify(report));
});

test('every Git preflight question runs outside the shared lock, with supplied slow-work time',t=>{
  const f=fixture(t),tree=f.tree('1');f.output(tree,'debug',16*GiB);
  const bin=join(f.s.dir,'git-tools'),clock=join(f.s.dir,'clock.json'),trace=join(f.s.dir,'git-questions.jsonl');mkdirSync(bin);
  durableRecord(clock,0);
  const resolved=spawnTest('sh',['-c','command -v git'],{env:f.s.env,encoding:'utf8'});assert.equal(resolved.status,0,resolved.stderr);
  const shim=generatedJavaScript(`#!${process.execPath}
import {acquire} from ${JSON.stringify(new URL('../landing/lock.ts',import.meta.url).href)};
import {gitArguments} from ${JSON.stringify(new URL('./git-arguments/main.ts',import.meta.url).href)};
import {durableRecord} from ${JSON.stringify(new URL('./durable-record.ts',import.meta.url).href)};
import {readFileSync,appendFileSync} from 'node:fs';import {spawnSync} from 'node:child_process';
const lock=acquire(${JSON.stringify(join(f.dir,'.lock'))});
if(!lock){process.stderr.write('Git question owns the shared pool lock');process.exit(91);}lock.release();
durableRecord(${JSON.stringify(clock)},Number(readFileSync(${JSON.stringify(clock)},'utf8'))+35000);
appendFileSync(${JSON.stringify(trace)},JSON.stringify(process.argv.slice(2))+'\\n');
const result=spawnSync(${JSON.stringify(resolved.stdout.trim())},gitArguments(process.argv.slice(2)),{stdio:'inherit'});
process.exitCode=result.status??1;`);
  writeFileSync(join(bin,'git'),shim,{mode:0o755});f.s.env.PATH=bin+':'+f.s.env.PATH;
  const report=reclaimDisk({...f.options,host:{...f.host,now:()=>Number(readFileSync(clock,'utf8'))}});
  assert.equal(report.removed.length,1,JSON.stringify(report));
  const questions=readFileSync(trace,'utf8').trim().split('\n');assert.ok(questions.length>5);
  assert.equal(report.maxLockHeldMs,0);assert.equal(Number(readFileSync(clock,'utf8')),questions.length*35_000);
});

test('reclamation reports each nonzero transaction once and its maximum',t=>{
  const f=fixture(t),tree=f.tree('1');f.output(tree,'debug',16*GiB);let now=0;
  const report=reclaimDisk({...f.options,host:{...f.host,now:()=>++now}});
  const rows=readFileSync(join(f.dir,'.lock.transactions.'+process.pid+'.jsonl'),'utf8').trim().split('\n').map(line=>JSON.parse(line) as DiskTransaction);
  assert.ok(rows.length>1);assert.ok(rows.every(row=>row.lockHeldMs>0));
  assert.equal(report.lockHeldMs,rows.reduce((sum,row)=>sum+row.lockHeldMs,0));
  assert.equal(report.maxLockHeldMs,Math.max(...rows.map(row=>row.lockHeldMs)));
});

test('pressure reclaims in cost order to a measured hysteresis goal, then stops',t=>{
  const f=fixture(t),a=f.tree('1'),b=f.tree('2'),c=f.tree('3'),unbuilt=f.tree('4');
  f.output(a);f.output(b);f.output(c);f.output(a,'debug',10*GiB);
  // Keep this target less recently used without a wall-clock decision.
  const report=reclaimDisk(f.options);
  assert.equal(report.triggerBytes,47*GiB,JSON.stringify(report?.kept));assert.equal(report.goalBytes,54*GiB,JSON.stringify(report?.kept));
  assert.deepEqual(report.removed.map(row=>row.kind),['obsolete-profile'],JSON.stringify(report?.kept));
  assert.equal(report.after,54*GiB,JSON.stringify(report?.kept));assert.ok(existsSync(unbuilt),JSON.stringify(report?.kept));
  const log=JSON.parse(readFileSync(join(f.dir,'.disk-reclaim.log'),'utf8')) as {root:string;allocatedBytes:number;freeBytesChange:number;facts:string[]};
  assert.equal(log.root,join(a,'target/debug'),JSON.stringify(report?.kept));assert.equal(log.allocatedBytes,10*GiB,JSON.stringify(report?.kept));assert.equal(log.freeBytesChange,10*GiB,JSON.stringify(report?.kept));
  assert.ok(log.facts.includes('resource lock held'),JSON.stringify(report?.kept));
  const repeated=reclaimDisk(f.options);
  assert.deepEqual(repeated.removed,[],'headroom prevents repeated eviction; kept='+JSON.stringify(repeated.kept));
});

test('pressure reclaims an explicitly detached task target and preserves every form of task work',t=>{
  const f=fixture(t),tree=f.tree('1');
  f.s.git(['switch','-q','-c','884'],tree);
  const head=f.s.commit({'private.txt':'committed task work'},'task commit',tree);
  writeFileSync(join(tree,'private.txt'),'uncommitted edit');writeFileSync(join(tree,'untracked.txt'),'untracked work');
  f.output(tree,'nts-dev',16*GiB);
  writeWorkerPresence(tree,'884','detached',10);
  const before=f.s.git(['status','--porcelain','--untracked-files=all'],tree);
  const capacity=new DiskCapacity({env:f.s.env,host:f.host,pool:f.options.pool,reclamation:{services:[],ownership:f.options.ownership}});
  const report=capacity.reclaim(f.dir)!;
  assert.deepEqual(report.removed.map(row=>[row.kind,row.tree,row.task,row.allocatedBytes]),[['detached-build-output',tree,'884',16*GiB]],JSON.stringify(report));
  assert.equal(existsSync(join(tree,'target')),false);
  assert.equal(f.s.git(['branch','--show-current'],tree),'884');assert.equal(f.s.git(['rev-parse','HEAD'],tree),head);
  assert.equal(f.s.git(['status','--porcelain','--untracked-files=all'],tree),before);
  assert.equal(readFileSync(join(tree,'private.txt'),'utf8'),'uncommitted edit');
  assert.equal(readFileSync(join(tree,'untracked.txt'),'utf8'),'untracked work');
  const logged=JSON.parse(readFileSync(join(f.dir,'.disk-reclaim.log'),'utf8'));
  assert.equal(logged.tree,tree);assert.equal(logged.task,'884');assert.equal(logged.allocatedBytes,16*GiB);
});

for(const cacheTag of [true,false])test('detached held profiles are reclaimed beside preserved and reported stray siblings; cache tag '+cacheTag,t=>{
  const f=fixture(t),tree=f.tree('1');f.s.git(['switch','-q','-c','938'],tree);
  const profiles=[f.output(tree,'nts-dev',8*GiB),f.output(tree,'clippy',4*GiB)];
  if(!cacheTag)rmSync(join(tree,'target/CACHEDIR.TAG'));
  const stray=join(tree,'target/696-base-matching'),scratch=join(tree,'target/accumulator-tests');
  writeFileSync(stray,'private experiment');mkdirSync(scratch);
  writeWorkerPresence(tree,'938','detached',10);
  const report=reclaimDisk(f.options);
  assert.deepEqual(report.removed.map(row=>row.root).sort(),profiles.sort(),JSON.stringify(report));
  assert.equal(report.removed.reduce((sum,row)=>sum+row.allocatedBytes,0),12*GiB);
  assert.ok(report.removed.every(row=>row.kind==='detached-build-output'&&row.tree===tree&&row.task==='938'));
  assert.equal(readFileSync(stray,'utf8'),'private experiment');assert.ok(lstatSync(scratch).isDirectory());
  for(const [root,writer] of [[stray,'historical issue #696'],[scratch,'compiler test scratch']]){
    assert.ok(report.kept.some(row=>row.root===root&&row.reason.includes(writer!)),JSON.stringify(report));
  }
  const log=readFileSync(join(f.dir,'.disk-reclaim.log'),'utf8').trim().split('\n').map(line=>JSON.parse(line));
  assert.deepEqual(log.map(row=>row.root).sort(),profiles);
});

test('a tagless Cargo build is reclaimed and rebuilt after task resume while its stray sibling survives',t=>{
  const f=fixture(t),tree=f.tree('1');f.s.git(['switch','-q','-c','938'],tree);
  f.s.commit({'Cargo.toml':'[package]\nname="resume-fixture"\nversion="0.0.0"\nedition="2021"\n[profile.nts-dev]\ninherits="dev"\ndebug=0\n',
    'src/main.rs':'fn main() { println!("task 938"); }\n'},'task source',tree);
  const p=new Pool(f.dir,f.options.pool.git,()=>{},{host:f.host,users:()=>[],reclamation:{services:[],ownership:f.options.ownership}});
  const profile=join(tree,'target/nts-dev'),binary=join(profile,'resume-fixture');
  const build=()=>{
    p.capacity.admitSync(join(tree,'target'),'the resumed build');
    const result=cargoSync(['build','--offline','--profile','nts-dev'],{cwd:tree,env:f.s.env,encoding:'utf8'});assert.equal(result.status,0,result.stderr);
  };
  mkdirSync(join(tree,'target'));
  f.setFree(100*GiB);build();f.outputs.set(profile,16*GiB);
  assert.equal(existsSync(join(tree,'target/CACHEDIR.TAG')),false,'Cargo did not create the target directory');
  const stray=join(tree,'target/experiment');writeFileSync(stray,'retained');
  p.detach('938');f.setFree(44*GiB);
  const report=p.capacity.reclaim(f.dir)!;
  assert.deepEqual(report.removed.map(row=>[row.root,row.kind]),[[profile,'detached-build-output']],JSON.stringify(report));
  assert.equal(existsSync(binary),false);assert.equal(readFileSync(stray,'utf8'),'retained');
  f.setFree(100*GiB);p.attach('938');assert.equal(workerPresence(tree,'938').state,'attached');build();
  const ran=spawnTest(binary,[],{cwd:tree,env:f.s.env,encoding:'utf8'});
  assert.equal(ran.status,0,ran.stderr);assert.equal(ran.stdout.trim(),'task 938');
  assert.equal(readFileSync(stray,'utf8'),'retained');
});

test('free targets precede detached targets, keeping two warm, then oldest detached first',t=>{
  const f=fixture(t),free=['1','2','3','4'].map(f.tree),newer=f.tree('5'),older=f.tree('6');
  free.forEach(tree=>f.output(tree));
  for(const [tree,branch,at] of [[newer,'884',20],[older,'885',10]] as const){
    f.s.git(['switch','-q','-c',branch],tree);f.output(tree);writeWorkerPresence(tree,branch,'detached',at);
  }
  const report=reclaimDisk(f.options),kinds=report.removed.map(row=>row.kind);
  assert.deepEqual(kinds,['free-build-output','free-build-output','detached-build-output'],JSON.stringify(report));
  assert.deepEqual(report.removed.slice(2).map(row=>row.tree),[older]);
  assert.equal(free.filter(tree=>existsSync(join(tree,'target'))).length,2);
});

test('attached, absent, corrupt, future and mismatched presence records retain task targets by name',t=>{
  for(const state of ['attached','missing','corrupt','future','wrong-branch','wrong-tree']){
    const f=fixture(t),tree=f.tree('1');f.s.git(['switch','-q','-c','884'],tree);f.output(tree,'debug',16*GiB);writeFileSync(join(tree,'target/stray'),'retained');
    if(state!=='missing')writeWorkerPresence(tree,'884',state==='attached'?'attached':'detached',10);
    const file=workerPresenceFile(tree);
    if(state==='corrupt')writeFileSync(file,'{broken');
    if(state==='future')writeFileSync(file,JSON.stringify({version:99}));
    if(state==='wrong-branch')writeWorkerPresence(tree,'885','detached',10);
    if(state==='wrong-tree'){const row=JSON.parse(readFileSync(file,'utf8'));writeFileSync(file,JSON.stringify({...row,ino:row.ino+1}));}
    const report=reclaimDisk(f.options);
    assert.deepEqual(report.removed,[],JSON.stringify(report));assert.ok(existsSync(join(tree,'target/debug')));assert.equal(readFileSync(join(tree,'target/stray'),'utf8'),'retained');
    assert.ok(report.kept.some(row=>row.reason.includes(state==='attached'||state==='missing'?'attached worker':file)),JSON.stringify(report));
  }
});

test('ordinary upkeep never evicts detached targets without pressure',t=>{
  const f=fixture(t),tree=f.tree('1');f.s.git(['switch','-q','-c','884'],tree);f.output(tree,'debug');
  writeWorkerPresence(tree,'884','detached',1);f.setFree(80*GiB);
  const report=reclaimDisk({...f.options,maintenance:{before:100,keep:2}});
  assert.deepEqual(report.removed,[]);assert.ok(existsSync(join(tree,'target/debug')));
});

test('ordinary upkeep keeps no warm target and waits for no idle time where new trees do not go',t=>{
  const at=(newTrees?:string)=>{
    const f=fixture(t),free=['1','2','3'].map(name=>f.tree(name)),held=f.tree('4');
    f.s.git(['switch','-q','-c','884'],held);
    for(const tree of [...free,held])f.output(tree);
    f.setFree(80*GiB);
    // Every tree moved after `before`: none is idle long enough.
    const report=reclaimDisk({...f.options,maintenance:{before:0,keep:2,newTrees:newTrees??f.options.pool.dir}});
    assert.ok(existsSync(join(held,'target')),'a held tree keeps its output');
    return [report.removed.map(row=>row.kind),free.filter(tree=>existsSync(join(tree,'target'))).length];
  };
  assert.deepEqual(at('/data/pool'),[['free-build-output','free-build-output','free-build-output'],0]);
  assert.deepEqual(at(),[[],3],'in the folder new trees go in, they wait');
});

test('a detached tree with a real cwd or target fd owner is retained',async t=>{
  for(const where of ['cwd','fd']){
    const f=fixture(t),tree=f.tree('1');f.s.git(['switch','-q','-c','884'],tree);const output=f.output(tree,'nts-dev',16*GiB);writeFileSync(join(tree,'target/stray'),'retained');
    writeWorkerPresence(tree,'884','detached',10);
    if(where==='cwd'){
      const child=spawn('cat',[],{cwd:tree,env:f.s.env,stdio:['pipe','ignore','pipe']});
      const exited=once(child,'exit');
      try{
        await once(child,'spawn');
        const report=reclaimDisk({...f.options,ownership:(root,target)=>assertNoProcessUsers([root,target],{pids:[child.pid!]})});
        assert.deepEqual(report.removed,[]);assert.match(report.kept.map(row=>row.reason).join('\n'),/owns cwd/);
      }finally{child.stdin.end();await exited;}
    }
    if(where==='fd'){
      const source=generatedJavaScript(`import{openSync,closeSync}from'node:fs';const fd=openSync(process.argv[1],'r');process.stdout.write('ready');process.stdin.resume();process.stdin.on('end',()=>closeSync(fd));`);
      const reader=spawn(process.execPath,['--input-type=module','-e',source,join(output,'built')],{cwd:f.s.dir,env:f.s.env,stdio:['pipe','pipe','pipe']});
      const closed=once(reader,'exit');let out='';reader.stdout.on('data',part=>{out+=String(part);});
      try{
        await waitFor('held target descriptor',()=>out.includes('ready'),{stopped:()=>reader.exitCode===null?undefined:'reader exited '+reader.exitCode});
        const report=reclaimDisk({...f.options,ownership:(root,target)=>assertNoProcessUsers([root,target],{pids:[reader.pid!]})});
        assert.deepEqual(report.removed,[]);assert.match(report.kept.map(row=>row.reason).join('\n'),/owns fd\//);
      }finally{reader.stdin.end();await closed;}
    }
    assert.ok(existsSync(output));assert.equal(readFileSync(join(tree,'target/stray'),'utf8'),'retained');
  }
});

test('detached targets recheck attachment and build claims after measuring',t=>{
  for(const guard of ['presence','claim','unit']){
    const f=fixture(t),tree=f.tree('1');f.s.git(['switch','-q','-c','884'],tree);f.output(tree,'nts-dev',16*GiB);writeFileSync(join(tree,'target/stray'),'retained');
    writeWorkerPresence(tree,'884','detached',10);let claimed=false;
    const report=reclaimDisk({...f.options,protectedRoots:()=>claimed?[{root:tree,target:join(tree,'target')}]:[],ownership:()=>{
      if(guard==='presence')writeWorkerPresence(tree,'884','attached',20);
      if(guard==='claim')claimed=true;
      if(guard==='unit')assertUnitTreeUnused([tree],{unit:'queued-build.service',workingDirectory:tree,rootDirectory:'',commands:[]});
    }});
    assert.deepEqual(report.removed,[],JSON.stringify(report));assert.ok(existsSync(join(tree,'target')));
    assert.match(report.kept.map(row=>row.reason).join('\n'),guard==='presence'?/attached worker/:guard==='claim'?/protected pool tree/:/queued-build.service owns WorkingDirectory/);
  }
});

test('a landing that leaves the build policy alone stops nothing, and a tree reset to it is published',t=>{
  const f=fixture(t),built=['1','2'].map(f.tree),unbuilt=['3','4'].map(f.tree);
  const profiles=built.map(tree=>f.output(tree,'debug',GiB));
  let landed=false;
  const report=reclaimDisk({...f.options,ownership:()=>{
    if(landed)return;
    landed=true;f.s.commit({'notes.md':'another task'},'a landing');
    f.s.git(['switch','-q','--detach','main'],unbuilt[1]);
  }});
  assert.equal(landed,true);
  assert.deepEqual([...profiles,...unbuilt].filter(existsSync),[],JSON.stringify(report.kept));
  assert.deepEqual(report.kept,[]);
});

test('a landing that changes a build policy file keeps the remaining build output, and unbuilt checkouts still go',t=>{
  for(const changed of ['Cargo.toml','rust-toolchain.toml']){
    const f=fixture(t),built=['1','2'].map(f.tree),unbuilt=['3','4'].map(f.tree);
    const profiles=built.map(tree=>f.output(tree,'debug',GiB));
    let landed=false;
    const report=reclaimDisk({...f.options,ownership:()=>{
      if(!landed){landed=true;f.s.commit({[changed]:'[workspace]\n[profile.nts-dev]\ndebug=1\n'},'a landing');}
    }});
    assert.equal(landed,true);
    assert.deepEqual(new Set(report.removed.map(row=>row.root)),new Set(unbuilt),JSON.stringify(report.kept));
    for(const profile of profiles){
      assert.ok(existsSync(profile));
      assert.match(report.kept.find(row=>row.root===profile)?.reason??'',/build policy changed/);
    }
  }
});

test('free build output keeps the checkout and two warm targets; unbuilt removal uses Git',t=>{
  const f=fixture(t),trees=['1','2','3'].map(f.tree),unbuilt=f.tree('4');
  for(const tree of trees)f.output(tree);
  const report=reclaimDisk(f.options);
  assert.equal(report.removed.filter(row=>row.kind==='unbuilt-checkout').length,1,JSON.stringify(report?.kept));
  assert.equal(existsSync(unbuilt),false,JSON.stringify(report?.kept));
  assert.ok(!f.s.git(['worktree','list','--porcelain']).includes(unbuilt),JSON.stringify(report?.kept));
  assert.equal(report.removed.filter(row=>row.kind==='free-build-output').length,1,JSON.stringify(report?.kept));
  assert.ok(trees.every(path=>existsSync(path)),( 'built checkouts remain registered')+'; kept='+JSON.stringify(report?.kept));
  assert.equal(trees.filter(path=>existsSync(join(path,'target'))).length,2,JSON.stringify(report?.kept));
});

test('an unbuilt checkout goes with what tools wrote in it, and stays for scratch younger than fourteen days',t=>{
  const f=fixture(t),day=24*3_600_000,aged=f.tree('1'),recent=f.tree('2');
  for(const tree of [aged,recent]){
    mkdirSync(join(tree,'third_party'),{recursive:true});symlinkSync(join(f.s.dir,'typescript.d'),join(tree,'third_party/typescript'));
    for(const path of ['node_modules/tool/index.js','tests/node_modules/tool.js','target/gate-costs/steps.json','target/tooling-types.tsbuildinfo','target/12-probe/result'])
      {mkdirSync(dirname(join(tree,path)),{recursive:true});writeFileSync(join(tree,path),'written');}
  }
  const report=reclaimDisk({...f.options,changedAt:path=>f.host.wallNow()-(path.startsWith(aged)?15:path.endsWith('result')?13:20)*day});
  assert.deepEqual(report.removed.map(row=>[row.root,row.kind]),[[aged,'unbuilt-checkout']],JSON.stringify(report));
  assert.equal(existsSync(aged),false);assert.ok(existsSync(join(recent,'target/12-probe/result')));
  assert.ok(report.kept.some(row=>row.root===recent&&row.reason==='scratch nobody declared, changed in the last 14 days: '+join(recent,'target/12-probe/result')),JSON.stringify(report));
});

for(const [work,reason,put] of [
  ['a branch',/branch remains owned: 884/,(s,tree)=>s.git(['switch','-q','-c','884'],tree)],
  ['a commit main does not hold',/unpublished detached commits/,(s,tree)=>s.commit({'new.ts':'export {};\n'},'unlanded',tree)],
  ['an edited file',/uncommitted changes/,(_s,tree)=>writeFileSync(join(tree,'Cargo.toml'),'edited')],
  ['an untracked file',/uncommitted changes/,(_s,tree)=>writeFileSync(join(tree,'notes.md'),'mine')],
  ['an untracked file in a tool folder that is not ignored',/uncommitted changes/,(_s,tree)=>{mkdirSync(join(tree,'tests/target'),{recursive:true});writeFileSync(join(tree,'tests/target.txt'),'mine');}],
  ['an ignored file no tool declares',/ignored local data: local\/value/,(_s,tree)=>{mkdirSync(join(tree,'local'));writeFileSync(join(tree,'local/value'),'mine');}],
  ['files in a submodule Git never fetched',/a submodule holds files: vendored/,(_s,tree)=>writeFileSync(join(tree,'vendored/notes'),'mine')],
  ['a corpus fetched into the tree itself',/ignored local data: third_party\/typescript\/patched/,(_s,tree)=>{mkdirSync(join(tree,'third_party/typescript'),{recursive:true});writeFileSync(join(tree,'third_party/typescript/patched'),'mine');}],
  ['a link no tool declares',/ignored local data: third_party\/mine/,(s,tree)=>{mkdirSync(join(tree,'third_party'));mkdirSync(join(s.dir,'third_party/mine'),{recursive:true});symlinkSync(s.dir,join(tree,'third_party/mine'));}],
  ['a rebase between two steps',/a Git operation is in progress: rebase-merge/,(s,tree)=>mkdirSync(join(s.git(['rev-parse','--absolute-git-dir'],tree),'rebase-merge'))],
  ['a presence record nobody can read',/worker\.json/,(_s,tree)=>writeFileSync(workerPresenceFile(tree),'{broken')],
] as [string,RegExp,(s:ReturnType<typeof scratchRepo>,tree:string)=>unknown][])test('an idle checkout with only tool output stays for '+work,t=>{
  const f=fixture(t);
  // As in nts, main names a submodule nobody fetched: an empty folder.
  f.s.git(['update-index','--add','--cacheinfo','160000,'+f.s.git(['rev-parse','HEAD'])+',vendored']);f.s.git(['commit','-q','-m','a submodule']);
  const tree=f.tree('1'),control=f.tree('2');
  for(const each of [tree,control]){mkdirSync(join(each,'target/gate-costs'),{recursive:true});writeFileSync(join(each,'target/gate-costs/steps.json'),'{}');}
  put(f.s,tree);f.setFree(100*GiB);
  const report=reclaimDisk({...f.options,maintenance:{before:Infinity,keep:2,newTrees:'/data/pool'}});
  assert.deepEqual(report.removed.map(row=>row.root),[control],JSON.stringify(report));
  assert.ok(existsSync(join(tree,'target/gate-costs/steps.json')));
  assert.ok(report.kept.some(row=>row.root===tree&&reason.test(row.reason)),JSON.stringify(report.kept));
});

test('an idle checkout with only tool output stays while a process works in it, and while that cannot be read',async t=>{
  const f=fixture(t),used=f.tree('1'),unread=f.tree('2'),control=f.tree('3');
  for(const each of [used,unread,control]){mkdirSync(join(each,'target/gate-costs'),{recursive:true});writeFileSync(join(each,'target/gate-costs/steps.json'),'{}');}
  const child=spawn('cat',[],{cwd:used,env:f.s.env,stdio:['pipe','ignore','pipe']}),exited=once(child,'exit');
  try{
    await once(child,'spawn');
    const report=reclaimDisk({...f.options,ownership:(root,target)=>{
      if(root===unread)throw Error('process ownership is unavailable: /proc/7/cwd');
      assertNoProcessUsers([root,target],{pids:[child.pid!]});
    }});
    assert.deepEqual(report.removed.map(row=>row.root),[control],JSON.stringify(report));
    assert.ok(existsSync(join(used,'target/gate-costs/steps.json'))&&existsSync(join(unread,'target/gate-costs/steps.json')));
    assert.match(report.kept.find(row=>row.root===used)?.reason??'',/owns cwd/);
    assert.match(report.kept.find(row=>row.root===unread)?.reason??'',/process ownership is unavailable/);
  }finally{child.stdin.end();await exited;}
});

test('warm means a finished nts-dev build of the current configuration, the newest first',()=>{
  const target=(tree:string)=>({tree,target:tree+'/target',service:false}),trees=['old','new','newest','clippy-only'].map(target);
  const rows=trees.map((row,index)=>({tree:row.tree,root:row.target,target:row.target,kind:'free-build-output' as const,movedAt:index}));
  const {retained}=orderReclamation(rows,trees,row=>row.tree!=='clippy-only');
  assert.deepEqual([...retained],['newest/target','new/target']);
});

test('a stash made in a checkout outlives it',t=>{
  const f=fixture(t),tree=f.tree('1');
  writeFileSync(join(tree,'Cargo.toml'),'stashed');f.s.git(['stash','push','-q'],tree);
  assert.deepEqual(reclaimDisk(f.options).removed.map(row=>row.root),[tree]);
  assert.match(f.s.git(['stash','show','-p','stash@{0}']),/\+stashed/);
});

for(const first of ['take','removal'] as const)test('a take racing an idle checkout removal: the '+first+' came first',t=>{
  const f=fixture(t),tree=f.tree('1'),added=join(f.s.dir,'added');mkdirSync(added);f.setFree(100*GiB);
  const p=new Pool(f.dir,f.options.pool.git,()=>{},{host:f.host,users:()=>[],reclamation:{services:[],ownership:f.options.ownership}});
  let taken:string|undefined;
  const take=()=>{taken=p.take('884').path;};
  const report=reclaimDisk({...f.options,maintenance:{before:Infinity,keep:2,newTrees:added},
    ownership:()=>{if(first==='removal')assert.throws(take,/tree resource lock is held/,'the claimed tree is never handed out');},
    // The plan has measured the tree and not claimed it yet.
    host:{...f.host,disk:(path:string)=>{if(first==='take'&&path===tree&&!taken)take();return f.host.disk(path);}}});
  if(first==='take'){
    assert.equal(taken,tree);assert.deepEqual(report.removed,[]);
    assert.ok(report.kept.some(row=>row.root===tree&&row.reason==='branch remains owned: 884'),JSON.stringify(report.kept));
    assert.equal(f.s.git(['branch','--show-current'],tree),'884');
  }else{
    assert.deepEqual(report.removed.map(row=>row.root),[tree],JSON.stringify(report));
    take();assert.ok(existsSync(taken!));assert.equal(f.s.git(['branch','--show-current'],taken!),'884');
  }
});

test('unbuilt checkout removal clears detached presence and keeps a future record and its tree',t=>{
  const f=fixture(t),old=f.tree('1'),future=f.tree('2');
  writeWorkerPresence(old,'ended-task','detached',10);
  const body=JSON.stringify({version:99});writeFileSync(workerPresenceFile(future),body);
  const report=reclaimDisk(f.options);
  assert.ok(report.removed.some(row=>row.kind==='unbuilt-checkout'&&row.root===old),JSON.stringify(report));
  assert.equal(existsSync(workerPresenceFile(old)),false);
  assert.ok(existsSync(future));assert.equal(readFileSync(workerPresenceFile(future),'utf8'),body);
  assert.ok(report.kept.some(row=>row.reason.includes(workerPresenceFile(future))&&row.reason.includes('future state version')),JSON.stringify(report));
});

test('a future presence appearing at the final ownership observation keeps the checkout',t=>{
  const f=fixture(t),tree=f.tree('1'),body=JSON.stringify({version:99});
  const report=reclaimDisk({...f.options,ownership:()=>writeFileSync(workerPresenceFile(tree),body)});
  assert.deepEqual(report.removed,[]);assert.ok(existsSync(tree));
  assert.equal(readFileSync(workerPresenceFile(tree),'utf8'),body);
  assert.ok(report.kept.some(row=>row.reason.includes('future state version')),JSON.stringify(report));
});

test('service targets offer obsolete whole profiles, never their current output',t=>{
  const f=fixture(t),tree=join(f.s.dir,'service');mkdirSync(tree);
  writeFileSync(join(tree,'Cargo.toml'),'[workspace]\n[profile.nts-dev]\ndebug=0\n');
  const current=f.output(tree),debug=f.output(tree,'debug',4*GiB),old=f.output(tree,'clippy',4*GiB);
  const marker=join(old,'.nts-complete.json');
  writeFileSync(marker,JSON.stringify({version:1,generation:'0'.repeat(64)}));
  f.options.services=[{tree,target:join(tree,'target'),service:true}];
  const report=reclaimDisk(f.options);
  assert.deepEqual(new Set(report.removed.map(row=>row.root)),new Set([debug,old]),JSON.stringify(report?.kept));
  assert.ok(existsSync(current),JSON.stringify(report?.kept));assert.ok(existsSync(tree),JSON.stringify(report?.kept));
  assert.equal(report.removed.some(row=>row.kind!=='obsolete-profile'),false,JSON.stringify(report?.kept));
});

test('both current service profiles survive legacy debug removal',t=>{
  const f=fixture(t),tree=join(f.s.dir,'service');mkdirSync(tree);
  writeFileSync(join(tree,'Cargo.toml'),'[workspace]\n[profile.nts-dev]\ndebug=0\n');
  const tests=f.output(tree),clippy=f.output(tree,'clippy'),debug=f.output(tree,'debug',16*GiB);
  const report=reclaimDisk({...f.options,services:[{tree,target:join(tree,'target'),service:true}]});
  assert.deepEqual(report.removed.map(row=>row.root),[debug],JSON.stringify(report?.kept));
  for(const path of [tests,clippy])assert.ok(existsSync(path),JSON.stringify(report?.kept));
});

test('corrupt and unknown profile markers keep the entire candidate inventory',t=>{
  for(const body of ['{broken',JSON.stringify({version:2,generation:'future'}),JSON.stringify({version:1,generation:42})]){
    const f=fixture(t),tree=f.tree('1'),current=f.output(tree),debug=f.output(tree,'debug');
    writeFileSync(join(current,'.nts-complete.json'),body);
    const report=reclaimDisk(f.options);
    assert.deepEqual(report.removed,[],JSON.stringify(report?.kept));assert.ok(report.kept.some(row=>row.root===tree),JSON.stringify(report?.kept));
    assert.ok(existsSync(debug),JSON.stringify(report?.kept));assert.ok(existsSync(current),JSON.stringify(report?.kept));
  }
});

test('a real cwd owner keeps a free scratch tree by name until it drains',async t=>{
  const f=fixture(t),tree=f.tree('1');
  const child=spawn('cat',[],{cwd:tree,env:f.s.env,stdio:['pipe','ignore','pipe']});
  const exited=once(child,'exit');let outsidePids:number[]=[];
  try{
    await once(child,'spawn');outsidePids=observeTreeProcesses([tree]).ignored.map(row=>row.pid);
    const report=reclaimDisk({...f.options,ownership:(root,target)=>assertNoProcessUsers([root,target])});
    assert.deepEqual(report.removed,[],JSON.stringify(report?.kept));
    assert.ok(report.kept.some(row=>row.root===tree&&row.reason.includes('process '+child.pid)&&row.reason.includes('cwd')),JSON.stringify(report));
  }finally{child.stdin.end();await exited;}
  const report=reclaimDisk({...f.options,ownership:(root,target)=>assertNoProcessUsers([root,target],{pids:[child.pid!,...outsidePids]})});
  assert.deepEqual(report.removed.map(row=>row.root),[tree],JSON.stringify(report));
  const facts=report.removed[0]!.facts;
  // The real user manager is present even when non-dumpable. Any ignored
  // observation names its exact PID/birth/cgroup in the removal receipt.
  assert.ok(facts.some(fact=>/ignored non-dumpable outside nts:.*systemd/.test(fact)),(JSON.stringify(facts))+'; kept='+JSON.stringify(report?.kept));
  const logged=JSON.parse(readFileSync(join(f.dir,'.disk-reclaim.log'),'utf8')) as {facts:string[]};
  assert.deepEqual(logged.facts,facts,JSON.stringify(report?.kept));
});

test('a real non-dumpable C child in the nts unit keeps its root by name',async t=>{
  const f=fixture(t),tree=f.tree('1'),executable=buildNonDumpable(f.s.dir,f.s.env);
  const child=spawn(executable,[tree],{env:f.s.env,stdio:['pipe','pipe','pipe']});
  const exited=once(child,'exit');let out='',error='';
  child.stdout.on('data',bytes=>{out+=String(bytes);});child.stderr.on('data',bytes=>{error+=String(bytes);});
  try{
    await waitFor('non-dumpable child readiness',()=>out.includes('ready\n'),{stopped:()=>child.exitCode===null?undefined:error||'child exited '+child.exitCode});
    const cgroup=processCgroup(child.pid!);assert.match(cgroup,/(?:^|\/)nts[.-]/);
    const report=reclaimDisk({...f.options,ownership:(root,target)=>assertNoProcessUsers([root,target])});
    assert.deepEqual(report.removed,[],JSON.stringify(report?.kept));
    assert.ok(report.kept.some(row=>row.root===tree&&row.reason.includes('unreadable tool process '+child.pid)),JSON.stringify(report));
  }finally{child.stdin.end();await exited;}
});

test('a stale previous-boot lock confers no ownership after reboot',t=>{
  const f=fixture(t),tree=f.tree('1'),debug=f.output(tree,'debug',16*GiB);
  const capacity=new DiskCapacity({env:f.s.env,host:f.host,pool:f.options.pool,reclamation:{services:[],ownership:f.options.ownership}});
  const identity=processIdentity(process.pid);assert.ok(identity);
  const previousBoot=identity.replace(/^[^ ]+/,'00000000-0000-0000-0000-000000000000');assert.notEqual(previousBoot,identity);
  writeFileSync(join(f.dir,'.lock'),previousBoot+'\n');
  // Below the low watermark (52 GiB); the removal reaches the high one (64 GiB).
  f.setFree(50*GiB);
  const report=capacity.reclaim(f.dir);assert.deepEqual(report?.removed.map(row=>row.root),[debug],JSON.stringify(report?.kept));
  assert.equal(existsSync(join(f.dir,'.lock')),false,JSON.stringify(report?.kept));
});

test('a protected tree, dirty/unpublished/branched tree and unreadable owner remain named',t=>{
  const f=fixture(t),leased=f.tree('1'),dirty=f.tree('2'),unpublished=f.tree('3'),branched=f.tree('4'),unreadable=f.tree('5');
  f.output(leased,'debug');f.output(unreadable,'debug');
  writeFileSync(join(dirty,'README.md'),'not committed');
  f.s.commit({'private.txt':'not published'},'private commit',unpublished);
  f.s.git(['switch','-q','-c','not-published'],branched);
  const report=reclaimDisk({...f.options,protectedRoots:()=>[{root:leased,target:join(leased,'target')}],
    ownership:(tree)=>{if(tree===unreadable)throw Error('unreadable owned unit');}});
  for(const tree of [leased,dirty,unpublished,branched,unreadable])assert.ok(existsSync(tree),JSON.stringify(report?.kept));
  const text=report.kept.map(row=>row.reason).join('\n');
  for(const expected of [/protected pool tree/,/uncommitted/,/unpublished detached/,/branch remains owned/,/unreadable owned unit/])assert.match(text,expected,JSON.stringify(report?.kept));
});

test('ignored local data, aliased roots and held resource locks prevent deletion',t=>{
  const f=fixture(t),local=f.tree('1'),aliased=f.tree('2'),locked=f.tree('3');
  mkdirSync(join(local,'local'));writeFileSync(join(local,'local/value'),'keep');
  const debug=f.output(locked,'debug');
  const saved=aliased+'.saved';renameSync(aliased,saved);symlinkSync(saved,aliased);
  const lock=GateResource.tryAcquire(locked+'.lock');assert.ok(lock);
  try{
    const report=reclaimDisk(f.options),text=report.kept.map(row=>row.reason).join('\n');
    assert.match(text,/ignored local data/,JSON.stringify(report?.kept));assert.match(text,/aliased root/,JSON.stringify(report?.kept));assert.match(text,/resource lock is held/,JSON.stringify(report?.kept));
    assert.ok(existsSync(join(local,'local/value')),JSON.stringify(report?.kept));assert.ok(existsSync(debug),JSON.stringify(report?.kept));assert.ok(lstatSync(aliased).isSymbolicLink(),JSON.stringify(report?.kept));
  }finally{lock.close();}
});

test('replacement between inventory and removal cannot borrow the acquired root identity',t=>{
  const f=fixture(t),tree=f.tree('1'),debug=f.output(tree,'debug');
  let changed=false;
  const report=reclaimDisk({...f.options,ownership:()=>{
    if(changed)return;changed=true;renameSync(debug,debug+'.old');mkdirSync(debug);writeFileSync(join(debug,'new'),'foreign generation');
  }});
  assert.match(report.kept.map(row=>row.reason).join('\n'),/identity changed/,JSON.stringify(report?.kept));
  assert.equal(readFileSync(join(debug,'new'),'utf8'),'foreign generation',JSON.stringify(report?.kept));
});

test('a reading never collects; an admission below the floor reclaims through the same owner',t=>{
  const f=fixture(t),tree=f.tree('1');f.output(tree,'debug',16*GiB);
  const capacity=new DiskCapacity({env:f.s.env,host:f.host,pool:f.options.pool,reclamation:{services:[],ownership:f.options.ownership}});
  assert.equal(capacity.reading(f.dir).freeBytes,44*GiB);assert.ok(existsSync(join(tree,'target/debug')));
  const service=join(f.s.dir,'builder');mkdirSync(service);
  capacity.admitSync(join(service,'target'),'a build',{report:line=>assert.fail('above the floor nothing waits: '+line)});
  assert.ok(existsSync(join(tree,'target/debug')),'above the floor nothing is reclaimed');
  f.setFree(39*GiB);
  capacity.admitSync(join(service,'target'),'a build',{report:line=>assert.fail('reclamation readmits it: '+line)});
  assert.equal(existsSync(join(tree,'target/debug')),false);assert.equal(capacity.reading(f.dir).freeBytes,55*GiB);
});

test('a temporary admission below the floor reclaims first, and holds no bytes',t=>{
  const f=fixture(t),tree=f.tree('1'),debug=f.output(tree,'debug',16*GiB);f.setFree(39*GiB);
  const capacity=new DiskCapacity({env:f.s.env,host:f.host,pool:f.options.pool,reclamation:{services:[],ownership:f.options.ownership}});
  const admission=new TemporaryAdmission({path:join(f.s.dir,'capture'),context:{kind:'standalone'},reservedBytes:GiB,host:f.host,capacity});
  const attempt=admission.attempt({what:'a capture'});
  assert.ok(attempt,'reclaim must preserve temporary admission');
  assert.equal(existsSync(debug),false);
  assert.equal(attempt.snapshot.freeBytes,55*GiB);
  const audit=JSON.parse(readFileSync(join(f.dir,'.disk-reclaim.log'),'utf8').split('\n')[0]!);
  assert.equal(audit.root,debug);assert.equal(audit.kind,'obsolete-profile');
  attempt.lease.release();
});

test('process ownership includes cwd, executable and open files and refuses unreadability',t=>{
  const f=fixture(t),root=join(f.s.dir,'owned'),proc=join(f.s.dir,'proc');mkdirSync(root);mkdirSync(proc);
  const pid=join(proc,'42');mkdirSync(join(pid,'fd'),{recursive:true});
  writeFileSync(join(pid,'comm'),'worker\n');
  writeFileSync(join(pid,'status'),'Uid:\t'+Array<number>(4).fill(process.getuid!()).join('\t')+'\n');
  writeFileSync(join(pid,'stat'),'42 (worker) '+['S',...Array<string>(18).fill('0'),'99'].join(' '));
  symlinkSync(root,join(pid,'cwd'));symlinkSync('/outside/node',join(pid,'exe'));
  assert.throws(()=>assertNoProcessUsers([root],{proc}),/42 owns cwd/);
  rmSync(join(pid,'cwd'));symlinkSync('/outside',join(pid,'cwd'));rmSync(join(pid,'exe'));symlinkSync(join(root,'program'),join(pid,'exe'));
  assert.throws(()=>assertNoProcessUsers([root],{proc}),/42 owns exe/);
  rmSync(join(pid,'exe'));symlinkSync('/outside/node',join(pid,'exe'));symlinkSync(join(root,'data')+' (deleted)',join(pid,'fd/7'));
  assert.throws(()=>assertNoProcessUsers([root],{proc}),/42 owns fd\/7/);
  rmSync(join(pid,'fd/7'));assert.doesNotThrow(()=>assertNoProcessUsers([root],{proc}));
  rmSync(join(pid,'exe'));assert.doesNotThrow(()=>assertNoProcessUsers([root],{proc}));
  symlinkSync('/outside/node',join(pid,'exe'));writeFileSync(join(pid,'comm'),'non-dumpable\n');
  writeFileSync(join(pid,'cgroup'),'0::/user.slice/session-2.scope\n');chmodSync(join(pid,'fd'),0);
  try{
    assert.match(assertNoProcessUsers([root],{proc}).join('\n'),/ignored non-dumpable outside nts: pid 42 non-dumpable/);
    writeFileSync(join(pid,'cgroup'),'0::/user.slice/nts-agent-private.service\n');
    assert.throws(()=>assertNoProcessUsers([root],{proc}),/unreadable tool process 42/);
    rmSync(join(pid,'cgroup'));assert.throws(()=>assertNoProcessUsers([root],{proc}),/keeps unreadable process/);
  }finally{chmodSync(join(pid,'fd'),0o700);}
});

test('typed unit execution properties preserve path and argument ownership',()=>{
  const root='/owned/tree',unit='owned.service';
  for(const property of ['ExecStartPre','ExecStart','ExecStartPost'] as const){
    for(const command of [{property,path:root+'/program',args:[]},{property,path:'/usr/bin/node',args:[root+'/argument with ; space']},
      {property,path:'/usr/bin/node',args:['--file='+root+'/config']},{property,path:'/usr/bin/node',args:['../tree/entry']}]){
      const reading:UnitTreeOwnership={unit,workingDirectory:'/owned/outside',rootDirectory:'',commands:[command]};
      assert.throws(()=>assertUnitTreeUnused([root],reading),/unit owned\.service owns ExecStart/);
    }
  }
  const command=['/usr/bin/node',['/outside/entry','quoted ; value'],false,0,0,0,0,0,0,0];
  const text=[{type:'s',data:'/outside'},{type:'s',data:''},...Array.from({length:3},()=>({type:'a(sasbttttuii)',data:[command]}))].map(row=>JSON.stringify(row)).join('\n');
  const reading=parseUnitTreeOwnership(unit,text);assert.deepEqual(reading.commands[0]!.args,command[1]);
  assert.doesNotThrow(()=>assertUnitTreeUnused([root],reading));
  assert.throws(()=>parseUnitTreeOwnership(unit,text.replace('a(sasbttttuii)','unknown')),/unreadable unit ExecStartPre/);
  assert.throws(()=>parseUnitTreeOwnership(unit,'{}'),/unreadable unit directories/);
  assert.throws(()=>assertUnitTreeUnused([root],{...reading,workingDirectory:root+'/cwd'}),/WorkingDirectory/);
  assert.throws(()=>assertUnitTreeUnused([root],{...reading,rootDirectory:root+'/root'}),/RootDirectory/);
  assert.doesNotThrow(()=>assertUnitTreeUnused([root],{...reading,workingDirectory:'~'}));
  assert.doesNotThrow(()=>assertUnitTreeUnused([root],{...reading,workingDirectory:'!/outside/absent'}));
  assert.throws(()=>assertUnitTreeUnused([root],{...reading,workingDirectory:'-/outside'}),/unresolved unit WorkingDirectory/);
  assert.throws(()=>assertUnitTreeUnused([root],{...reading,workingDirectory:'!!/outside'}),/unresolved unit WorkingDirectory/);
});

test('unreadable typed unit properties name the unit, property and rejected value',()=>{
  const unit='nts-full-check-count.service',properties=['ExecStartPre','ExecStart','ExecStartPost'] as const;
  const command=(path:string)=>[path,[path,'--shared','/outside/controller.lock'],false,0,0,0,0,0,0,0];
  for(const [index,property] of properties.entries()){
    const rows:{type:string;data:unknown}[]=[{type:'s',data:'/outside'},{type:'s',data:''},...properties.map(()=>({type:'a(sasbttttuii)',data:[command('/usr/bin/flock'),command('/usr/bin/node')]}))];
    const text=()=>rows.map(row=>JSON.stringify(row)).join('\n');
    const reading=parseUnitTreeOwnership(unit,text());
    assert.equal(reading.commands.length,6,'every command in every property is retained');
    assert.doesNotThrow(()=>assertUnitTreeUnused(['/owned/tree'],reading));
    for(const entry of [command('flock'),['/usr/bin/flock'],['/usr/bin/flock',[42],false,0,0,0,0,0,0,0]]){
      rows[index+2]={type:'a(sasbttttuii)',data:[entry]};
      assert.throws(()=>parseUnitTreeOwnership(unit,text()),error=>{
        assert.ok(error instanceof Error);
        for(const value of [unit,property,JSON.stringify(entry)])assert.ok(error.message.includes(value),error.message);
        return true;
      });
    }
    const lines=text().split('\n');lines[index+2]='{broken';
    assert.throws(()=>parseUnitTreeOwnership(unit,lines.join('\n')),error=>error instanceof Error&&[unit,property,'{broken'].every(value=>error.message.includes(value)));
  }
});

function startPreFixture(t:TestContext){
  const f=fixture(t),tree=f.tree('1'),outside=join(f.s.dir,'outside');mkdirSync(outside);
  const entry=join(tree,'entry'),prelude=join(outside,'prelude.mjs'),ready=join(outside,'ready');
  writeFileSync(entry,'#!/bin/sh\nexit 0\n',{mode:0o755});
  writeFileSync(prelude,generatedJavaScript(`import {writeFileSync,watch} from 'node:fs';watch(${JSON.stringify(outside)},()=>{});writeFileSync(${JSON.stringify(ready)},'ready');`));
  const env=f.s.env;
  const ctl=(...args:string[])=>{
    const result=testUserManager('systemctl',args,{env});
    assert.equal(result.status,0,result.stderr);
    return result.stdout;
  };
  const launch=(unit:string,executable:string,properties:string[]=[],now?:()=>number,launchEnv=env)=>
    spawnTestUnit(['--collect','--quiet','--no-block','--unit='+unit,'--working-directory='+outside,
      '-p','LimitCORE=0','-p','ExecStartPre='+process.execPath+' '+prelude,...properties,'--',executable],
    {env:launchEnv,...(now?{now}:{})});
  const holdStart=()=>{
    const unit='nts-agent-1368-start-order-'+randomUUID()+'.service';
    const run=startTestUnit(['--collect','--quiet','--wait','--pipe','--unit='+unit,'--service-type=oneshot',
      '--working-directory='+outside,'-p','LimitCORE=0','--',
      process.execPath,'-e','require("node:fs").watch(".",()=>{});'],{env});
    return {...observeStartPreUnit(run.ended,()=>ctl('stop',unit)),unit,ready:()=>waitFor('the ordering dependency to activate',()=>
      /^ActiveState=activating$/m.test(ctl('show',unit,'-p','ActiveState')),{stopped:run.stopped}),
    };
  };
  return {tree,outside,entry,ready,env,ctl,launch,holdStart};
}

function observeStartPreUnit<T>(completion:Promise<T>,requestStop:()=>void){
  let settled=false,stopRequested=false,fault:{error:unknown}|undefined;
  void completion.then(()=>{settled=true;},error=>{settled=true;fault={error};});
  return {completion,stop:()=>{
    if(!settled&&!stopRequested){requestStop();stopRequested=true;}
  },stopped:()=>{
    if(fault)throw fault.error;
    return settled?'fixture unit ended':undefined;
  }};
}

function acquiredStartPreUnit(started:ReturnType<typeof spawnTestUnit>,requestStop:()=>void){
  assert.equal(started.status,0,started.stderr);
  assert.ok(started.completion,'the no-block launch exposes its terminal outcome');
  return observeStartPreUnit(started.completion,requestStop);
}

async function drainStartPre(primary:unknown,...cleanup:readonly (()=>unknown)[]):Promise<void>{
  const failures=new Set<unknown>();
  if(primary!==undefined)failures.add(primary);
  for(const step of cleanup)try{await step();}catch(error){failures.add(error);}
  const [first,...rest]=failures;
  if(failures.size===1)throw first;
  if(rest.length){
    if(first instanceof UserManagerError&&rest.every(error=>error instanceof UserManagerError))
      throw first.within(`fixture drain also failed (${rest.map(String).join(', ')})`);
    throw new AggregateError([...failures],String(first));
  }
}

test('a failed unit systemd still remembers owns nothing; the same unit running does',async t=>{
  const {tree,outside,env,ctl}=startPreFixture(t),unit='nts-agent-1139-unit-rest-'+randomUUID()+'.service',release=join(outside,'release');
  const script=join(tree,'hold.cjs');
  writeFileSync(script,generatedJavaScript(`const {existsSync,watch}=require('node:fs'),release=process.argv[2];
const end=()=>{if(existsSync(release))process.exit(7);};watch(${JSON.stringify(outside)},end);end();`));
  // Without --collect the ended unit stays loaded, as failed.
  const run=startTestUnit(['--quiet','--wait','--unit='+unit,'--working-directory='+outside,'-p','LimitCORE=0','-p','CollectMode=inactive','--',process.execPath,script,release],{env});
  try{
    await waitFor('the unit to run',()=>/^ActiveState=active$/m.test(ctl('show',unit,'-p','ActiveState')),{stopped:run.stopped});
    assert.throws(()=>assertNoUnitUsers([tree],[unit]),error=>error instanceof TreeOwned&&error.message==='unit '+unit+' owns ExecStart argument '+script);
    writeFileSync(release,'');await run.ended;
    assert.match(ctl('show',unit,'-p','ActiveState,LoadState'),/ActiveState=failed/);
    assert.doesNotThrow(()=>assertNoUnitUsers([tree],[unit]));
  }finally{writeFileSync(release,'');await run.ended;testUserManager('systemctl',['reset-failed',unit],{env});}
});

test('an activating start-pre unit owns its future executable before PID zero starts',async t=>{
  const {tree,outside,entry,ready,ctl,launch,holdStart}=startPreFixture(t);
  const alias=join(outside,'entry-alias');symlinkSync(entry,alias);
  for(const executable of [entry,alias]){
    const unit='nts-agent-709-unit-entry-'+randomUUID()+'.service';
    const blocker=holdStart();
    let target:ReturnType<typeof acquiredStartPreUnit>|undefined,invocation:string|undefined,primary:unknown;
    try{
      await blocker.ready();
      target=acquiredStartPreUnit(launch(unit,executable,['-p','After='+blocker.unit]),()=>ctl('stop',unit));
      const queued=ctl('show',unit,'--all','-p','ActiveState,SubState,Job,InvocationID,CPUUsageNSec');
      assert.match(queued,/^ActiveState=inactive$/m);
      assert.match(queued,/^SubState=dead$/m);
      assert.match(queued,/^Job=[1-9]\d*$/m);
      assert.match(queued,/^InvocationID=$/m);
      assert.match(queued,/^CPUUsageNSec=\[not set\]$/m);
      blocker.stop();
      await blocker.completion;
      await waitFor('owned pre-exec barrier',()=>existsSync(ready),{stopped:target.stopped});
      const state=ctl('show',unit,'-p','ActiveState,SubState,ExecMainPID,InvocationID');
      assert.match(state,/^ActiveState=activating$/m);
      assert.match(state,/^SubState=start-pre$/m);assert.match(state,/^ExecMainPID=0$/m);
      invocation=/^InvocationID=([a-f0-9]{32})$/m.exec(state)?.[1];
      assert.ok(invocation);
      assert.throws(()=>assertNoUnitUsers([tree],[unit]),error=>error instanceof Error&&error.message.includes('unit '+unit+' owns ExecStart path '+executable));
      assert.ok(existsSync(entry));
    }catch(error){primary=error;}
    await drainStartPre(primary,()=>target?.stop(),blocker.stop,()=>target?.completion,()=>blocker.completion,
      ()=>rmSync(ready,{force:true}));
    assert.ok(target);
    const outcome=await target.completion;
    assert.equal(outcome.activeState,'failed');
    assert.equal(outcome.subState,'failed');
    assert.equal(outcome.invocation,invocation);
    const {cpu}=outcome;
    switch(cpu.kind){
      case 'accounted': assert.ok(cpu.cpuUsec>=0);break;
      case 'CPUUsageNSec-unavailable': assert.deepEqual(cpu,{kind:'CPUUsageNSec-unavailable'});break;
      default: cpu satisfies never;
    }
  }
});

test('a queued start job that never enters its cgroup expires by name',async t=>{
  const {entry,ready,ctl,launch,holdStart}=startPreFixture(t);
  const unit='nts-agent-1368-stalled-start-'+randomUUID()+'.service',blocker=holdStart();
  let target:ReturnType<typeof acquiredStartPreUnit>|undefined,primary:unknown,joined=false,now=0;
  try{
    await blocker.ready();
    target=acquiredStartPreUnit(launch(unit,entry,['-p','After='+blocker.unit],()=>now),()=>ctl('stop',unit));
    assert.match(ctl('show',unit,'-p','Job'),/^Job=[1-9]\d*$/m);
    now=TEST_HANG_MS;
    await assert.rejects(target.completion,{message:`fixture unit ${unit}: start job did not enter its cgroup; no progress for ${TEST_HANG_MS} ms`});
    joined=true;
    assert.equal(existsSync(ready),false,'the start job was stopped before ExecStartPre ran');
  }catch(error){primary=error;}
  await drainStartPre(primary,()=>target?.stop(),blocker.stop,()=>joined?undefined:target?.completion,()=>blocker.completion);
});

function startPreManagerShim(outside:string,env:NodeJS.ProcessEnv,unit:string,
  fault?:{monitoring:string;attempts:string}):NodeJS.ProcessEnv{
  const bin=join(outside,'bin');mkdirSync(bin);
  const commandEntry=new URL('../differential/command-entry/main.ts',import.meta.url).href;
  const environment=new URL('./test-environment.ts',import.meta.url).href;
  const fixtureUnit=new URL('./test-unit.ts',import.meta.url).href;
  const clientPath='/usr/bin:/bin';
  let delegatePath=clientPath;
  if(fault){
    const delegate=join(outside,'delegate');mkdirSync(delegate);
    delegatePath=delegate+':'+clientPath;
    writeFileSync(join(delegate,'systemctl'),generatedJavaScript(`#!${process.execPath}
import {appendFileSync,existsSync,readFileSync} from 'node:fs';
import {runAsCommand} from ${JSON.stringify(commandEntry)};
import {testEnvironment} from ${JSON.stringify(environment)};
import {testUserManager} from ${JSON.stringify(fixtureUnit)};
runAsCommand(import.meta.url,()=>{
  const args=process.argv.slice(3);
  const fault=${JSON.stringify(fault)};
  const target=args[0]==='show'&&args.includes(${JSON.stringify(unit)})&&args.includes('CPUUsageNSec');
  if(target&&existsSync(fault.monitoring)&&(!existsSync(fault.attempts)||readFileSync(fault.attempts,'utf8').length<2)){
    appendFileSync(fault.attempts,'x');
    process.stderr.write('Failed to connect to bus: Connection refused\\n');
    return 1;
  }
  const real=testUserManager('systemctl',args,{env:testEnvironment({PATH:${JSON.stringify(clientPath)}})});
  if(real.error)throw real.error;
  process.stdout.write(real.stdout);
  process.stderr.write(real.stderr);
  return real.status??1;
});
`),{mode:0o755});
  }
  writeFileSync(join(bin,'systemctl'),generatedJavaScript(`#!${process.execPath}
import {runAsCommand} from ${JSON.stringify(commandEntry)};
import {testEnvironment} from ${JSON.stringify(environment)};
import {testUserManager} from ${JSON.stringify(fixtureUnit)};
runAsCommand(import.meta.url,()=>{
  const args=process.argv.slice(3);
  const real=testUserManager('systemctl',args,{env:testEnvironment({PATH:${JSON.stringify(delegatePath)}})});
  if(real.error)throw real.error;
  const target=args[0]==='show'&&args.includes(${JSON.stringify(unit)})&&args.includes('CPUUsageNSec');
  const stopped=${!fault}&&target&&/^ActiveState=failed$/m.test(real.stdout)&&/^Job=$/m.test(real.stdout)&&
    /^InvocationID=[a-f0-9]{32}$/m.test(real.stdout)&&/^ControlGroup=$/m.test(real.stdout);
  process.stdout.write(stopped?real.stdout.replace(/^CPUUsageNSec=\\d+$/m,'CPUUsageNSec=[not set]'):real.stdout);
  process.stderr.write(real.stderr);
  return real.status??1;
});
`),{mode:0o755});
  const launchEnv={...env};
  assignTestValues(launchEnv,{PATH:bin+':'+env.PATH});
  return launchEnv;
}

test('a stopped start-pre invocation reports unavailable terminal CPUUsageNSec',async t=>{
  const {outside,entry,ready,env,ctl,launch}=startPreFixture(t);
  const unit='nts-agent-1368-unaccounted-start-'+randomUUID()+'.service';
  // This host retains real start-pre CPU (the stopped probe measured 5,830,000 ns).
  // Supply systemd's explicit sentinel only on the stopped invocation's snapshot.
  const target=acquiredStartPreUnit(launch(unit,entry,[],undefined,startPreManagerShim(outside,env,unit)),()=>ctl('stop',unit));
  let invocation:string|undefined,primary:unknown;
  try{
    await waitFor('the unaccounted unit to enter ExecStartPre',()=>existsSync(ready),{stopped:target.stopped});
    const active=ctl('show',unit,'-p','SubState,InvocationID,ExecMainPID');
    assert.match(active,/^SubState=start-pre$/m);
    assert.match(active,/^ExecMainPID=0$/m);
    invocation=/^InvocationID=([a-f0-9]{32})$/m.exec(active)?.[1];
    assert.ok(invocation);
  }catch(error){primary=error;}
  await drainStartPre(primary,target.stop,()=>target.completion);
  assert.deepEqual(await target.completion,{activeState:'failed',subState:'failed',invocation,cpu:{kind:'CPUUsageNSec-unavailable'}});
});

test('a no-block monitor preserves an early user-manager fault for a later join',async t=>{
  const {outside,entry,env,ctl,launch}=startPreFixture(t);
  const unit='nts-agent-1368-unanswered-start-'+randomUUID()+'.service';
  const fault={monitoring:join(outside,'monitoring'),attempts:join(outside,'attempts')};
  const started=launch(unit,entry,[],()=>{writeFileSync(fault.monitoring,'');return 0;},startPreManagerShim(outside,env,unit,fault));
  assert.equal(started.status,0,started.stderr);
  const completion=started.completion;
  assert.ok(completion);
  let joined=false,primary:unknown;
  try{
    await waitFor('the failed no-block monitor to stop and release its unit',()=>
      /^LoadState=not-found$/m.test(ctl('show',unit,'-p','LoadState')));
    await assert.rejects(completion,error=>error instanceof UserBusUnreachableError&&error.kind==='user-manager'&&error.phase==='tooling-setup'&&
      error.message.includes(unit)&&/\(2 attempts\): Failed to connect to bus: Connection refused; then Failed to connect to bus: Connection refused/.test(error.message));
    joined=true;
    assert.equal(readFileSync(fault.attempts,'utf8'),'xx');
  }catch(error){primary=error;}
  await drainStartPre(primary,()=>{
    if(!joined&&/^LoadState=loaded$/m.test(ctl('show',unit,'-p','LoadState')))ctl('stop',unit);
  },()=>joined?undefined:completion);
});

test('unit paths follow outside aliases and symlink before parent components',t=>{
  const f=fixture(t),tree=f.tree('1'),outside=join(f.s.dir,'outside');mkdirSync(outside);
  mkdirSync(join(tree,'nested'));writeFileSync(join(tree,'entry'),'input');symlinkSync(join(tree,'nested'),join(outside,'jump'));
  const reading:UnitTreeOwnership={unit:'alias.service',workingDirectory:outside,rootDirectory:'',commands:[]};
  assert.throws(()=>assertUnitTreeUnused([tree],{...reading,workingDirectory:join(outside,'jump')}),/owns WorkingDirectory.* -> /);
  assert.throws(()=>assertUnitTreeUnused([tree],{...reading,rootDirectory:join(outside,'jump')}),/owns RootDirectory.* -> /);
  for(const argument of [outside+'/jump/../entry','jump/../entry']){
    assert.throws(()=>assertUnitTreeUnused([tree],{...reading,commands:[{property:'ExecStart',path:process.execPath,args:[argument]}]}),/owns ExecStart argument.* -> /);
  }
  assert.throws(()=>assertUnitTreeUnused([tree],{...reading,commands:[{property:'ExecStart',path:process.execPath,args:[outside+'/jump/not-yet-created']}]}),/owns ExecStart argument.* -> /);
  symlinkSync(f.dir,join(outside,'pool-alias'));
  assert.throws(()=>assertUnitTreeUnused([tree],{...reading,rootDirectory:join(outside,'pool-alias')}),/owns RootDirectory.* -> /);
});

test('unit arguments with a name too long to exist walk up, and other errors still refuse',t=>{
  const f=fixture(t),tree=f.tree('1'),outside=join(f.s.dir,'outside');mkdirSync(outside);
  mkdirSync(join(tree,'nested'));symlinkSync(join(tree,'nested'),join(outside,'jump'));
  const long='x'.repeat(300),reading:UnitTreeOwnership={unit:'inline.service',workingDirectory:outside,rootDirectory:'',commands:[]};
  const argument=(value:string):UnitTreeOwnership=>({...reading,commands:[{property:'ExecStart',path:process.execPath,args:['-e',value]}]});
  // A `node -e` script is read as a relative path past NAME_MAX.
  for(const value of [long+';process.exit(0)',outside+'/'+long+'/entry',outside+'/missing/'+long])assert.doesNotThrow(()=>assertUnitTreeUnused([tree],argument(value)));
  assert.throws(()=>assertUnitTreeUnused([tree],argument(outside+'/jump/'+long)),/owns ExecStart argument.* -> /);
  assert.throws(()=>assertUnitTreeUnused([tree],argument('jump/'+long)),/owns ExecStart argument.* -> /);
  assert.throws(()=>assertUnitTreeUnused([tree],argument(tree+'/'+long)),/owns ExecStart argument/);
  symlinkSync('loop',join(outside,'loop'));
  assert.throws(()=>assertUnitTreeUnused([tree],argument(outside+'/loop/entry')),error=>error instanceof Error&&/unreadable unit inline\.service ExecStart argument/.test(error.message)&&(error.cause as NodeJS.ErrnoException).code==='ELOOP');
  mkdirSync(join(outside,'closed'));chmodSync(join(outside,'closed'),0);
  try{
    assert.throws(()=>assertUnitTreeUnused([tree],argument(outside+'/closed/entry')),error=>error instanceof Error&&/unreadable unit inline\.service ExecStart argument/.test(error.message)&&(error.cause as NodeJS.ErrnoException).code==='EACCES');
  }finally{chmodSync(join(outside,'closed'),0o700);}
});

test('a unit argument past PATH_MAX through existing components and a symlink into the tree refuses',t=>{
  const f=fixture(t),tree=f.tree('1'),outside=join(f.s.dir,'outside');mkdirSync(outside);mkdirSync(join(tree,'inner'));
  // Built relatively, so no single call needs a path past PATH_MAX.
  const name='d'.repeat(200),depth=25;
  const built=spawnTest('sh',['-c','cd "$1" && for i in $(seq '+depth+'); do mkdir "$2" && cd "$2" || exit 1; done && ln -s "$3" s','chain',outside,name,join(tree,'inner')],{env:f.s.env,encoding:'utf8'});
  try{
    assert.equal(built.status,0,built.stderr);
    const argument=outside+('/'+name).repeat(depth)+'/s/file';assert.ok(Buffer.byteLength(argument)>4096);
    const reading:UnitTreeOwnership={unit:'deep.service',workingDirectory:outside,rootDirectory:'',commands:[{property:'ExecStart',path:process.execPath,args:[argument]}]};
    assert.throws(()=>assertUnitTreeUnused([tree],reading),error=>error instanceof Error&&/unreadable unit deep\.service ExecStart argument/.test(error.message)&&(error.cause as NodeJS.ErrnoException).code==='ENAMETOOLONG');
    // A component past NAME_MAX after the deep prefix still cannot walk past it.
    assert.throws(()=>assertUnitTreeUnused([tree],{...reading,commands:[{property:'ExecStart',path:process.execPath,args:[argument+'/'+'x'.repeat(300)]}]}),/unreadable unit deep\.service ExecStart argument/);
  }finally{
    const removed=spawnTest('rm',['-rf','--',join(outside,name)],{env:f.s.env,encoding:'utf8'});assert.equal(removed.status,0,removed.stderr);
  }
});

for(const cacheTag of [true,false])test('build admission reclaims surplus proven profiles beside unknown siblings; cache tag '+cacheTag,t=>{
  const f=fixture(t),old=f.tree('1'),newer=f.tree('2'),newest=f.tree('3');
  for(const tree of [old,newer,newest]){
    f.output(tree,'nts-dev',26*GiB);f.output(tree,'clippy',GiB);
  }
  // Explicit order, independent of the machine's clock or filesystem times.
  for(const [index,tree] of [old,newer,newest].entries()){
    const saved=f.s.env.GIT_COMMITTER_DATE;f.s.env.GIT_COMMITTER_DATE='@'+(1000000000+index)+' +0000';
    try{f.s.git(['switch','-q','-c','clock-'+index],tree);f.s.git(['switch','-q','--detach','main'],tree);}finally{if(saved===undefined)delete f.s.env.GIT_COMMITTER_DATE;else f.s.env.GIT_COMMITTER_DATE=saved;}
  }
  const evidence=join(old,'target','unowned-scratch','evidence');mkdirSync(join(old,'target','unowned-scratch'));writeFileSync(evidence,'preserve this evidence');
  if(!cacheTag)rmSync(join(old,'target/CACHEDIR.TAG'));
  f.setFree(39*GiB);
  const root=join(f.s.dir,'builder');mkdirSync(root);writeFileSync(join(root,'Cargo.toml'),'[workspace]\n');
  const capacity=new DiskCapacity({env:f.s.env,host:f.host,pool:f.options.pool,reclamation:{services:[],ownership:f.options.ownership}});
  capacity.admitSync(join(root,'target'),'a build',{report:line=>assert.fail('reclamation readmits it: '+line)});
  assert.equal(existsSync(join(old,'target/nts-dev')),false);
  assert.ok(existsSync(join(newest,'target/nts-dev')));
  assert.ok(existsSync(join(newer,'target/nts-dev')),'pressure reclaims toward the high watermark while keeping two warm targets');
  assert.equal(readFileSync(evidence,'utf8'),'preserve this evidence');
  assert.ok(capacity.reading(f.dir).admitted);
  const log=readFileSync(join(f.dir,'.disk-reclaim.log'),'utf8').trim().split('\n').map(line=>JSON.parse(line));
  assert.deepEqual(log.map(row=>row.root),[join(old,'target/clippy'),join(old,'target/nts-dev')]);assert.ok(log.every(row=>row.kind==='free-build-output'));
});

test('a disk wait names every retained warm target, unknown sibling and ownership guard',t=>{
  const f=fixture(t),trees=['1','2','3'].map(f.tree);
  for(const tree of trees){f.output(tree,'nts-dev');f.output(tree,'clippy',GiB);}
  const extra=join(trees[2]!,'target/unowned-scratch');mkdirSync(extra);writeFileSync(join(extra,'evidence'),'kept');
  f.setFree(40*GiB-1);
  const root=join(f.s.dir,'builder');mkdirSync(root);
  const capacity=new DiskCapacity({env:f.s.env,host:f.host,pool:f.options.pool,reclamation:{services:[],ownership:()=>{throw Error('unit protected-build.service owns WorkingDirectory');}}});
  const lines:string[]=[];
  capacity.admitSync(join(root,'target'),'a build',{everyMs:1,report:line=>{lines.push(line);if(lines.length===1)f.setFree(40*GiB);}});
  const first=lines[0]!;
  assert.match(first,/^disk: a build waits for disk: 40\.0 GiB free, below the 40\.0 GiB floor\nDisk reclamation:/);
  for(const tree of trees)assert.ok(first.includes(tree),first);
  assert.match(first,/two warm free targets retained/);
  assert.match(first,/unowned-scratch: unrecognized target content; writer: unknown/);
  assert.match(first,/protected-build.service owns WorkingDirectory/);
  assert.match(lines[1]!,/^disk: a build admitted after/);
  assert.deepEqual(capacity.diskWaits(),[]);
});

for(const detached of [false,true])for(const guard of ['claim','marker','tracked','lock','unit'])test('granular profile deletion rechecks '+guard+' beside removal; detached '+detached,t=>{
  const f=fixture(t),trees=['1','2','3'].map(f.tree),old=trees[2]!;
  for(const tree of trees){f.output(tree);f.output(tree,'clippy',GiB);}
  const profile=join(old,'target/nts-dev');mkdirSync(join(old,'target/unowned-scratch'));
  if(detached){f.s.git(['switch','-q','-c','938'],old);writeWorkerPresence(old,'938','detached',10);}
  // Equal fixture recency retains trees 1 and 2. Tree 3 offers both profiles.
  let claimed=false;
  const lock=guard==='lock'?GateResource.tryAcquire(old+'.lock'):null;
  if(guard==='lock')assert.ok(lock);
  try{
    const report=reclaimDisk({...f.options,protectedRoots:()=>claimed?[{root:profile,target:profile}]:[],ownership:(_tree,root)=>{
      if(root!==profile)return;
      if(guard==='claim')claimed=true;
      if(guard==='marker')writeFileSync(join(profile,'.nts-complete.json'),'{broken');
      if(guard==='tracked'){f.s.git(['add','-f','target/nts-dev/built'],old);}
      if(guard==='unit')throw Error('unit profile-builder.service owns profile');
    }});
    assert.ok(existsSync(profile),JSON.stringify(report));
    const reason=report.kept.map(row=>row.reason).join('\n');
    assert.match(reason,guard==='claim'?/protected pool tree/:guard==='marker'?/JSON/:guard==='tracked'?detached?/tracked target content/:/uncommitted changes/:guard==='lock'?/resource lock is held/:/profile-builder.service/);
  }finally{lock?.close();}
});

for(const detached of [false,true])test('unproved profiles and unknown siblings are retained without displacing compatible warm trees; detached '+detached,t=>{
  const f=fixture(t),a=f.tree('1'),b=f.tree('2'),unproved=f.tree('3');
  for(const tree of [a,b]){f.output(tree);f.output(tree,'clippy',GiB);}
  const profile=f.output(unproved);rmSync(join(profile,'.nts-complete.json'));rmSync(join(unproved,'target/CACHEDIR.TAG'));
  mkdirSync(join(unproved,'target/unowned-scratch'));
  if(detached){f.s.git(['switch','-q','-c','938'],unproved);writeWorkerPresence(unproved,'938','detached',10);}
  f.setFree(100*GiB);
  const report=reclaimDisk({...f.options,maintenance:{before:Infinity,keep:2}});
  assert.deepEqual(report.removed,[],JSON.stringify(report));
  assert.ok(report.kept.some(row=>detached?row.root===unproved&&row.reason.includes('branch remains owned'):row.root===profile&&row.reason.includes('neither Cargo cache identity nor a completion marker')),JSON.stringify(report));
  for(const tree of [a,b])assert.ok(report.kept.some(row=>row.root===join(tree,'target')&&row.reason==='two warm free targets retained'));
});

test('a tagless target offers debug only through obsolete-profile ownership',t=>{
  const f=fixture(t),tree=f.tree('1'),debug=f.output(tree,'debug',16*GiB);
  rmSync(join(tree,'target/CACHEDIR.TAG'));
  const report=reclaimDisk(f.options);
  assert.deepEqual(report.removed.map(row=>[row.root,row.kind]),[[debug,'obsolete-profile']],JSON.stringify(report));
  assert.equal(report.kept.some(row=>row.root===debug),false,'one report cannot both remove and retain the same debug profile');
});

for(const bytes of [GiB,16*GiB])test('slow deletion releases the pool lock before draining '+bytes+' bytes',t=>{
  const f=fixture(t),tree=f.tree('1'),profile=f.output(tree,'debug',bytes);mkdirSync(join(tree,'target/evidence'));
  let entered=0,now=0;
  const report=reclaimDisk({...f.options,host:{...f.host,now:()=>now},removePayload:(payload,kind,remove)=>{
    entered++;now+=bytes/GiB*60_000;assert.equal(kind,'obsolete-profile');assert.equal(existsSync(profile),false);
    const lock=acquire(join(f.dir,'.lock'));assert.ok(lock,'pool lock is available throughout the deletion barrier');
    try{
      assert.equal(f.host.disk(f.dir).freeBytes,44*GiB,'rename credits no bytes');
      assert.ok(existsSync(payload));
      const row=diskTrash({dir:f.dir},f.host.wallNow())[0]!;
      assert.equal(row.allocatedBytes,bytes);assert.equal(row.kind,kind);
    }finally{lock.release();}
    const nested=reclaimDisk(f.options);assert.deepEqual(nested.removed,[],'a live drainer keeps its payload');
    remove();
  }});
  assert.equal(report.lockHeldMs,0,'supplied slow-delete minutes are excluded from measured lock hold');
  t.diagnostic(JSON.stringify({bytes,deleteMs:now,lockHeldMs:report.lockHeldMs}));
  assert.equal(entered,1);assert.equal(report.removed.length,1);assert.equal(report.after,44*GiB+bytes);
  assert.deepEqual(diskTrash({dir:f.dir},f.host.wallNow()),[]);
});

test('interrupted partial deletion is resumed and accounted once, even after pressure ends',t=>{
  const f=fixture(t),tree=f.tree('1');f.output(tree,'debug',16*GiB);mkdirSync(join(tree,'target/evidence'));
  const interrupted=reclaimDisk({...f.options,removePayload:(payload,_kind)=>{
    rmSync(join(payload,'built'));throw Error('deliberate interrupted drain');
  }});
  assert.equal(interrupted.removed.length,0);assert.match(interrupted.kept.map(row=>row.reason).join('\n'),/interrupted drain/);
  assert.equal(f.host.disk(f.dir).freeBytes,44*GiB,'partial trash still occupies its supplied bytes');
  const entry=diskTrash({dir:f.dir},f.host.wallNow())[0]!;
  const file=join(entry.path,'manifest.json'),row=JSON.parse(readFileSync(file,'utf8'));row.at=f.host.wallNow()-3_600_001;writeFileSync(file,JSON.stringify(row));
  f.setFree(60*GiB);const resumed=reclaimDisk(f.options);
  assert.equal(resumed.triggered,false);assert.equal(resumed.removed.length,1);
  assert.ok(resumed.kept.some(row=>row.root===entry.path&&row.reason.includes('stuck')));
  assert.deepEqual(diskTrash({dir:f.dir},f.host.wallNow()),[]);
  const log=readFileSync(join(f.dir,'.disk-reclaim.log'),'utf8').trim().split('\n');assert.equal(log.length,1);
  assert.deepEqual(reclaimDisk(f.options).removed,[]);
});

test('unknown manifest kinds never gain a trash deletion grant',t=>{
  const f=fixture(t),tree=f.tree('1');f.output(tree,'debug',16*GiB);mkdirSync(join(tree,'target/evidence'));
  reclaimDisk({...f.options,removePayload:()=>{throw Error('leave payload');}});
  const entry=diskTrash({dir:f.dir},f.host.wallNow())[0]!,file=join(entry.path,'manifest.json'),row=JSON.parse(readFileSync(file,'utf8'));
  row.removal.kind='user-data';writeFileSync(file,JSON.stringify(row));
  const report=reclaimDisk(f.options);
  assert.ok(existsSync(join(entry.path,'payload')));assert.deepEqual(report.removed,[]);
  assert.match(report.kept.map(row=>row.reason).join('\n'),/invalid disk trash manifest/);
});

test('a child that exits holding the kernel drainer lock leaves recoverable trash',t=>{
  const f=fixture(t),tree=f.tree('1');f.output(tree,'debug',16*GiB);mkdirSync(join(tree,'target/evidence'));
  reclaimDisk({...f.options,removePayload:()=>{throw Error('crash boundary');}});
  const entry=diskTrash({dir:f.dir},f.host.wallNow())[0]!;
  const source=generatedJavaScript(`
import {GateResource} from ${JSON.stringify(new URL('./gate-resource.ts',import.meta.url).href)};
const owner=GateResource.tryAcquire(${JSON.stringify(join(entry.path,'.drain.lock'))});
if(!owner)throw Error('control did not acquire trash lock');
console.log('kernel drainer lock held');throw Error('deliberate drainer crash');`);
  const crashed=spawnTest(process.execPath,['--input-type=module','-e',source],{env:f.s.env,encoding:'utf8'});
  assert.equal(crashed.status,1,crashed.stderr);assert.match(crashed.stdout,/kernel drainer lock held/);assert.match(crashed.stderr,/deliberate drainer crash/);
  assert.equal(f.host.disk(f.dir).freeBytes,44*GiB);
  assert.equal(reclaimDisk(f.options).removed.length,1);
  assert.deepEqual(diskTrash({dir:f.dir},f.host.wallNow()),[]);
});

test('a failed Git trash removal stays registered and never falls back to recursive removal',t=>{
  const f=fixture(t),tree=f.tree('1');
  const report=reclaimDisk({...f.options,removePayload:(payload,_kind,remove)=>{
    writeFileSync(join(payload,'unexpected.txt'),'retain this new data');remove();
  }});
  assert.equal(report.removed.length,0);assert.equal(existsSync(tree),false);
  const entry=diskTrash({dir:f.dir},f.host.wallNow())[0]!,payload=join(entry.path,'payload');
  assert.equal(readFileSync(join(payload,'unexpected.txt'),'utf8'),'retain this new data');
  assert.ok(f.s.git(['worktree','list','--porcelain']).includes(payload));
  const resumed=reclaimDisk(f.options);assert.equal(resumed.removed.length,0);
  assert.equal(readFileSync(join(payload,'unexpected.txt'),'utf8'),'retain this new data');
});

test('recovery retires Git registration after a crash between payload removal and registry cleanup',t=>{
  const f=fixture(t);f.tree('1');
  reclaimDisk({...f.options,removePayload:(payload)=>{rmSync(payload,{recursive:true});throw Error('removed bytes before registry');}});
  const entry=diskTrash({dir:f.dir},f.host.wallNow())[0]!,payload=join(entry.path,'payload');
  assert.equal(existsSync(payload),false);assert.ok(f.s.git(['worktree','list','--porcelain']).includes(payload));
  const report=reclaimDisk(f.options);assert.equal(report.removed.length,1,JSON.stringify(report));
  assert.equal(f.s.git(['worktree','list','--porcelain']).includes(payload),false);
  assert.deepEqual(diskTrash({dir:f.dir},f.host.wallNow()),[]);
});

test('only empty UUID envelopes with unheld empty lock metadata are recovered without a manifest',t=>{
  const f=fixture(t),root=join(f.dir,DISK_TRASH);mkdirSync(root);
  const ids=[0,1,2,3,4].map(n=>'00000000-0000-0000-0000-'+String(n).padStart(12,'0'));
  for(const id of ids)mkdirSync(join(root,id));
  writeFileSync(join(root,ids[1]!,'.drain.lock'),'');
  writeFileSync(join(root,ids[2]!,'payload'),'unknown bytes');
  writeFileSync(join(root,ids[3]!,'.drain.lock'),'');
  const held=GateResource.tryAcquire(join(root,ids[3]!,'.drain.lock'));assert.ok(held);
  writeFileSync(join(root,ids[4]!,'manifest.json'),'{broken');
  try{
    reclaimDisk(f.options);
    assert.deepEqual(readdirSync(root).sort(),ids.slice(2));
    assert.equal(readFileSync(join(root,ids[2]!,'payload'),'utf8'),'unknown bytes');
  }finally{held.close();}
  reclaimDisk(f.options);assert.deepEqual(readdirSync(root).sort(),[ids[2],ids[4]]);
});

for(const published of [false,true])test('a listed trash envelope retired before locking is silent; published '+published,t=>{
  const f=fixture(t);
  let entry:string;
  if(published){
    const tree=f.tree('1');f.output(tree,'debug',16*GiB);mkdirSync(join(tree,'target/evidence'));
    reclaimDisk({...f.options,removePayload:()=>{throw Error('leave published envelope');}});
    entry=diskTrash({dir:f.dir},f.host.wallNow())[0]!.path;
  }else{
    entry=join(f.dir,DISK_TRASH,'00000000-0000-0000-0000-000000000001');mkdirSync(entry,{recursive:true});
  }
  f.setFree(60*GiB);
  let retired=false;
  const report=reclaimDisk({...f.options,locked:<T>(body:()=>T)=>withLock(join(f.dir,'.lock'),()=>{
    if(!retired){retired=true;rmSync(entry,{recursive:true});}
    return body();
  })});
  assert.equal(retired,true,'retirement happens after the listing and before the first locked observation');
  assert.deepEqual(report.removed,[],'the retiring owner already completed this entry');
  assert.deepEqual(report.kept.filter(row=>!row.routine),[],'a stale listing produces no retention diagnostic');
  assert.equal(existsSync(entry),false);
});

test('a listed staging envelope gains its manifest and payload before locking without a stale diagnostic',t=>{
  const f=fixture(t),tree=f.tree('1');f.output(tree,'debug',16*GiB);mkdirSync(join(tree,'target/evidence'));
  reclaimDisk({...f.options,removePayload:()=>{throw Error('leave envelope for staging control');}});
  const entry=diskTrash({dir:f.dir},f.host.wallNow())[0]!.path,file=join(entry,'manifest.json'),payload=join(entry,'payload');
  const manifest=readFileSync(file),saved=join(f.s.dir,'staging-payload');renameSync(payload,saved);rmSync(file);
  const owner=GateResource.tryAcquire(join(entry,'.drain.lock'));assert.ok(owner);
  f.setFree(60*GiB);
  let published=false;
  try{
    const report=reclaimDisk({...f.options,locked:<T>(body:()=>T)=>withLock(join(f.dir,'.lock'),()=>{
      if(!published){published=true;renameSync(saved,payload);writeFileSync(file,manifest);}
      return body();
    })});
    assert.equal(published,true,'publication happens after the listing and before the locked classification');
    assert.deepEqual(report.removed,[],'the live drainer retains its payload');
    assert.deepEqual(report.kept.filter(row=>!row.routine),[],'the published manifest replaces the stale missing-manifest observation');
    assert.ok(existsSync(payload));assert.deepEqual(readFileSync(file),manifest);
  }finally{owner.close();}
  assert.equal(reclaimDisk(f.options).removed.length,1,'recovery drains the payload after its owner releases');
});

test("reclamation offers exactly the shared classifier's obsolete profiles, which the count reads too",t=>{
  const f=fixture(t),tree=join(f.s.dir,'service');mkdirSync(tree);
  writeFileSync(join(tree,'Cargo.toml'),'[workspace]\n[profile.nts-dev]\ndebug=0\n');
  const target=join(tree,'target');
  f.output(tree);f.output(tree,'debug',4*GiB);const old=f.output(tree,'clippy',4*GiB);f.output(tree,'release',4*GiB);
  writeFileSync(join(old,'.nts-complete.json'),JSON.stringify({version:1,generation:'0'.repeat(64)}));
  const expected=[...targetProfiles(target,name=>buildGeneration(tree,name))].filter(row=>row.state==='obsolete').map(row=>row.root);
  assert.deepEqual(expected,[join(target,'debug'),old]);
  const report=reclaimDisk({...f.options,services:[{tree,target,service:true}]});
  assert.deepEqual(report.removed.map(row=>row.root).sort(),[...expected].sort(),JSON.stringify(report.kept));
  assert.ok(report.removed.every(row=>row.kind==='obsolete-profile'));
});

test('the classifier names a corrupt or future marker with its reader\'s own message, and never reads it as unknown',t=>{
  const f=fixture(t),tree=f.tree('1'),current=f.output(tree);
  const file=join(current,'.nts-complete.json');
  for(const [body,message] of [['{broken',/JSON/],[JSON.stringify({version:2,generation:'future'}),/unsupported future state version 2/],[JSON.stringify({version:1,generation:42}),/^invalid profile generation /]] as const){
    writeFileSync(file,body);
    assert.throws(()=>profileMarker(current,null),(error:unknown)=>error instanceof ProfileMarkerError&&error.file===file&&message.test(error.message));
    assert.throws(()=>[...targetProfiles(join(tree,'target'),()=>null)],ProfileMarkerError);
  }
});


test('Cargo target/tmp is metadata and cannot keep the legacy scratch migration alive',t=>{
  const f=fixture(t),tree=f.tree('1'),path=join(tree,'target/tmp');
  mkdirSync(path,{recursive:true});writeFileSync(join(path,'metadata'),'Cargo integration scratch');
  const report=reclaimDisk(f.options);
  assert.ok(!report.removed.some(row=>row.kind==='legacy-scratch'));
  assert.deepEqual(report.removed.map(row=>row.kind),['unbuilt-checkout'],'nor its checkout');
});

test("reclamation's ownership guard reads the supplied host's unit view and processes, never the account's manager",t=>{
  const s=scratchRepo(t,'disk-reclamation-observed-ownership');
  const tree=join(s.dir,'tree'),target=join(tree,'target','debug');mkdirSync(target,{recursive:true});
  const view=(units:UnitTreeOwnership[],users:ReturnType<typeof observeTreeProcesses>['users']=[])=>observedReclaimOwnership({
    unitUsers:()=>({kind:'fixed',units}),
    processUsers:(roots,scope,options)=>{
      assert.deepEqual([roots,scope,options?.includeSelf],[[tree,target],undefined,true]);
      return {users,ignored:[],unreadable:[]};
    },
  });
  assert.deepEqual(view([])(tree,target),[]);
  assert.deepEqual(view([{unit:'elsewhere.service',workingDirectory:s.dir,rootDirectory:'',commands:[]}])(tree,target),[]);
  assert.throws(()=>view([{unit:'build.service',workingDirectory:join(tree,'target'),rootDirectory:'',commands:[]}])(tree,target),
    /^TreeOwned: unit build\.service owns WorkingDirectory /);
  assert.throws(()=>view([],[{pid:41,command:'cargo',where:'its working directory',link:'cwd',path:target}])(tree,target),/^TreeOwned: process 41 owns cwd in /);
});
