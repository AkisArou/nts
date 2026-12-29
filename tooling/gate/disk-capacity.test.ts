import assert from 'node:assert/strict';
import {test,type TestContext} from 'node:test';
import {readFileSync,readdirSync,writeFileSync} from 'node:fs';
import {spawnSync} from 'node:child_process';
import {join,relative} from 'node:path';
import {DiskCapacity,DISK_CAPACITY,DISK_FLOORS,RECLAIM_AGAIN_MS,DiskFullError,diskFloor,diskFull} from './disk-capacity.ts';
import {diskMount} from './host-observations.ts';
import {ownMemory} from './test-memory.ts';
import {GateResource} from './gate-resource.ts';
import {testScratch} from './test-scratch.ts';
import {TemporaryAdmission} from './admission.ts';
import {acquire,processIdentity} from '../landing/lock.ts';
import {testEnvironment} from './test-environment.ts';
import {instrumentPolicy,readStepInstrument} from './step-result.ts';
import {DiskState,DiskTransactions,type DiskTransaction} from './disk-transaction.ts';
const GiB=2**30;

test('transaction observations measure a real critical section and report only after release',t=>{
  const root=testScratch(t,'disk-transaction-observer'),path=join(root,'.lock');let now=0;
  const rows:DiskTransaction[]=[];
  const owner=new DiskTransactions(path,{now:()=>now},row=>{
    const control=acquire(path);assert.ok(control,'observer runs after lock release');control.release();rows.push(row);
  });
  owner.run('claim-publish',root,()=>{now+=7;});
  assert.throws(()=>owner.run('claim-failure',root,()=>{now+=3;throw Error('control');}),/control/);
  assert.deepEqual(rows.map(row=>[row.operation,row.lockHeldMs,row.maximumLockHeldMs,row.status]),[
    ['claim-publish',7,7,'completed'],['claim-failure',3,7,'failed'],
  ]);
  assert.equal(rows[0]!.identity,processIdentity(process.pid));
});

test('advisory transaction damage and stale identities cannot change a lock decision',t=>{
  const root=testScratch(t,'disk-transaction-sidecar'),path=join(root,'.lock');
  const owner=new DiskTransactions(path,{now:()=>0}),lock=acquire(path);assert.ok(lock);
  try{
    assert.equal(owner.describeHolder(),'holder phase unknown');
    for(const text of ['', '{broken', '{}']){
      writeFileSync(path+'.transaction.json',text);assert.equal(owner.describeHolder(),'holder phase unknown');
    }
    const row={pid:process.pid,identity:processIdentity(process.pid),unit:'fixture.scope',operation:'detach',root,phase:'publish'};
    writeFileSync(path+'.transaction.json',JSON.stringify(row));assert.match(owner.describeHolder(),/holder transaction detach.*phase publish/);
    writeFileSync(path+'.transaction.json',JSON.stringify({...row,identity:row.identity+'-old'}));assert.match(owner.describeHolder(),/stale transaction sidecar/);
  }finally{lock.release();}
});

test('prepare rejects an ABA mutation by generation even when its bytes are restored',t=>{
  const root=testScratch(t,'disk-generation-aba'),state=new DiskState(new DiskTransactions(join(root,'.lock'),{now:()=>0}));
  let observations=0,value='original',publications=0;
  const result=state.prepared('control',root,()=>{
    observations++;
    if(observations===1){const intent=state.begin(root,'change');value='changed';state.end(intent);value='original';}
    return value;
  },seen=>{publications++;return seen;});
  assert.equal(result,'original');assert.equal(observations,2);assert.equal(publications,1);
});

test('preparation observations expose each retry and cumulative latency under supplied churn',t=>{
  const root=testScratch(t,'disk-preparation-churn'),rows:DiskTransaction[]=[];let now=0,observations=0;
  const owner=new DiskTransactions(join(root,'.lock'),{now:()=>now},row=>rows.push(row)),state=new DiskState(owner);
  const result=state.prepared('churn',root,()=>{
    observations++;now+=35_000;
    if(observations<=3){const intent=state.begin(join(root,'other'),'churn-control');state.end(intent);}
    return 'prepared';
  },value=>value);
  assert.equal(result,'prepared');assert.equal(observations,4);
  const publications=rows.filter(row=>row.operation==='churn-publish');
  assert.deepEqual(publications.map(row=>[row.preparation?.attempt,row.preparation?.retries,row.preparation?.invalidation,row.preparation?.elapsedMs,row.preparation?.observationMs]),[
    [1,1,'generation',35_000,35_000],[2,2,'generation',70_000,35_000],[3,3,'generation',105_000,35_000],[4,3,undefined,140_000,35_000],
  ]);
  assert.equal(new Set(publications.map(row=>row.preparation?.id)).size,1);
  assert.equal(Math.max(...rows.map(row=>row.lockHeldMs)),0);
});

test('shallow membership timing reports its entry count without counting the hold twice',t=>{
  const root=testScratch(t,'disk-phase-timing'),rows:DiskTransaction[]=[];let now=0;
  const owner=new DiskTransactions(join(root,'.lock'),{now:()=>now},row=>rows.push(row));
  owner.run('capture',root,()=>{owner.measure('pool-membership-capture',()=>{now+=7;return 13;},entries=>entries);now+=2;});
  assert.deepEqual(rows[0]!.phases,[{phase:'pool-membership-capture',entries:13,lockHeldMs:7}]);
  assert.equal(rows[0]!.lockHeldMs,9);assert.equal(owner.totalLockHeldMs,9);
});

test('an intent is retired once, and a second retirement changes no generation',t=>{
  const root=testScratch(t,'disk-idempotent-intents'),state=new DiskState(new DiskTransactions(join(root,'.lock'),{now:()=>0}));
  const intent=state.begin(root,'control');
  state.end(intent);const retiredGeneration=state.read().generation;
  state.end(intent);assert.equal(state.read().generation,retiredGeneration);
});

test('dead intent births expire, a live one fences its root, and future transaction state is never overwritten',t=>{
  const root=testScratch(t,'disk-intent-birth'),env=ownMemory(join(root,'observations'),{disk:{freeBytes:100*GiB,freeInodes:100}});
  const capacity=new DiskCapacity({env,pool:null});
  const intent=capacity.state.begin(root,'reclaim');
  assert.equal(capacity.fencedBy(join(root,'target'))?.id,intent.id);
  const row=capacity.state.read();
  writeFileSync(capacity.state.file,JSON.stringify({...row,intents:[{...intent,identity:intent.identity+'-departed'}]}));
  assert.equal(capacity.fencedBy(join(root,'target')),undefined);
  const future=JSON.stringify({version:99,generation:row.generation,intents:[]});writeFileSync(capacity.state.file,future);
  assert.throws(()=>capacity.state.begin(root,'reclaim'),/version/);
  assert.equal(readFileSync(capacity.state.file,'utf8'),future);
});

/** A capacity over one fixture filesystem whose free bytes the test sets, and
 * whose reclamation is counted (it frees what `freed` says). */
function fixtureCapacity(t:TestContext,name:string,freeBytes:number){
  const root=testScratch(t,name),dir=join(root,'observations');
  const env=ownMemory(dir,{disk:{freeBytes,freeInodes:100}});
  const setFree=(bytes:number)=>{ownMemory(dir,{disk:{freeBytes:bytes,freeInodes:100}});};
  const capacity=new DiskCapacity({env,pool:null});
  let reclaimed=0,freed=0;
  capacity.reclaim=(()=>{reclaimed++;if(freed)setFree(capacity.reading(root).freeBytes+freed);return null;}) as typeof capacity.reclaim;
  capacity.host.allocatedBytes=path=>{throw Error('no du while admitting or waiting: '+path);};
  return {root,env,capacity,setFree,reclaims:()=>reclaimed,free:(bytes:number)=>{freed=bytes;}};
}

test('above its floor a job is admitted at once, whatever the old claim and presence files say',t=>{
  const {root,capacity,reclaims}=fixtureCapacity(t,'disk-above-floor',40*GiB);
  // Every file pre-statfs code counted: build promises, temporary claims and
  // a version-2 presence record that pre-11-26 readers took for attached.
  const live={pid:process.pid,identity:processIdentity(process.pid)};
  writeFileSync(join(root,'.disk-builds.json'),JSON.stringify({version:1,claims:[{id:'b',...live,root,target:join(root,'target')}]}));
  writeFileSync(join(root,'.disk-builds.json.temporaries.json'),JSON.stringify({version:1,claims:[{id:'t',...live,path:root,bytes:30*GiB}]}));
  const reading=capacity.reading(join(root,'target','nts-dev'));
  assert.deepEqual({admitted:reading.admitted,free:reading.freeBytes,floor:reading.floorBytes,mount:reading.mount},{admitted:true,free:40*GiB,floor:40*GiB,mount:'/'});
  capacity.admitSync(join(root,'target'),'a build',{report:line=>assert.fail('an admitted build reports nothing: '+line)});
  assert.equal(reclaims(),0,'no reclamation above the floor');
  assert.deepEqual(capacity.diskWaits(),[]);
});

test('below its floor reclamation runs once, then the job waits on statfs alone until free returns',async t=>{
  const {root,capacity,setFree,reclaims}=fixtureCapacity(t,'disk-below-floor',39*GiB);
  const lines:string[]=[];let reads=0;
  const reading=capacity.reading.bind(capacity);
  capacity.reading=path=>{if(++reads===6)setFree(41*GiB);return reading(path);};
  const waits:number[]=[];
  await capacity.admit(join(root,'target'),'a build',{everyMs:1,report:line=>{lines.push(line);waits.push(capacity.diskWaits().length);}});
  assert.equal(reclaims(),1,'one reclamation, not one per reading');
  assert.ok(reads>=6);
  assert.deepEqual(lines,['disk: a build waits for disk: 39.0 GiB free, below the 40.0 GiB floor',lines[1]]);
  assert.match(lines[1]!,/^disk: a build admitted after \d+ s$/);
  assert.equal(waits[0],1,'the wait is recorded while it waits');
  assert.deepEqual(capacity.diskWaits(),[],'and removed once admitted');
});

test('a job that writes several folders waits for the disk below its floor alone, once, without reclaiming; on the other disk it starts at once',async t=>{
  const {root,capacity,reclaims}=fixtureCapacity(t,'disk-folders',100*GiB);
  const [job,data,tmp]=[join(root,'job'),join(root,'data'),join(root,'tmp')],free={[job]:100*GiB,[data]:39*GiB,[tmp]:GiB};
  const mounts:Record<string,string>={[job]:'/',[data]:'/mnt/nts-data',[tmp]:'/tmp'};
  // Three filesystems: the two that have a floor, each also read at its mount, and one with none.
  capacity.host.disk=path=>{
    const [folder,mount]=Object.entries(mounts).find(([folder,mount])=>path===mount||path.startsWith(folder))!;
    return {freeBytes:free[folder]!,freeInodes:100,mount};
  };
  let reads=0;const reading=capacity.reading.bind(capacity);
  capacity.reading=path=>{if(path.startsWith(data)&&++reads===4)free[data]=41*GiB;return reading(path);};
  const seen:unknown[]=[];
  const admit=(folders:string[])=>capacity.admitFolders(folders,'a count',{everyMs:1,reclaims:false,
    report:line=>{if(line.includes(' waits for disk'))seen.push(...capacity.diskWaits().map(wait=>[wait.anchor,wait.freeBytes/GiB]));}});
  await admit([job,tmp]);
  assert.deepEqual([seen,reads],[[],0],'the control: no wait where every disk it writes has room, and none for a disk with no floor');
  await admit([job,data,join(data,'target'),tmp]);
  assert.deepEqual(seen,[['/mnt/nts-data',39]],'its one wait names the disk and what is free there');
  assert.equal(reads,4,'the second folder on that disk is not read again');
  assert.equal(reclaims(),0);
});

test('reclamation that brings free back above the floor admits without a wait',t=>{
  const {root,capacity,reclaims,free}=fixtureCapacity(t,'disk-reclaimed',30*GiB);
  free(20*GiB);
  capacity.admitSync(join(root,'target'),'a build',{everyMs:1,report:line=>assert.fail('no wait: '+line)});
  assert.equal(reclaims(),1);
});

test('a waiting admission reclaims again only after RECLAIM_AGAIN_MS',t=>{
  const {root,capacity,setFree}=fixtureCapacity(t,'disk-reclaim-again',30*GiB);
  let now=0,reads=0;const at:number[]=[];capacity.host.now=()=>now;
  capacity.reclaim=(()=>{at.push(now);return null;}) as typeof capacity.reclaim;
  const reading=capacity.reading.bind(capacity);
  capacity.reading=path=>{reads++;now+=RECLAIM_AGAIN_MS/4;if(reads===20)setFree(41*GiB);return reading(path);};
  capacity.admitSync(join(root,'target'),'a build',{everyMs:1,report:()=>{}});
  assert.ok(at.length>=3,'it reclaims again while it still waits');
  for(let i=1;i<at.length;i++)assert.ok(at[i]!-at[i-1]!>=RECLAIM_AGAIN_MS,'never sooner than RECLAIM_AGAIN_MS');
});

test('a waiting temporary is recorded, admitted once free returns, and its lease holds nothing',async t=>{
  const {root,capacity,setFree}=fixtureCapacity(t,'disk-temporary',39*GiB);
  const admission=new TemporaryAdmission({path:root,context:{kind:'standalone'},reservedBytes:GiB,host:capacity.host,capacity});
  const lines:string[]=[];
  const refused=admission.attempt({what:'test capture',report:line=>lines.push(line)});
  assert.equal(refused,null);
  assert.deepEqual(capacity.diskWaits().map(wait=>[wait.what,wait.freeBytes,wait.floorBytes,wait.holders]),[['test capture',39*GiB,40*GiB,[]]]);
  setFree(40*GiB);
  const admitted=admission.attempt({what:'test capture',report:line=>lines.push(line)});
  assert.ok(admitted);
  assert.deepEqual({...admitted.snapshot},{context:'standalone',freeBytes:40*GiB,diskFloorBytes:40*GiB,mount:'/',reservedBytes:GiB,admitted:true});
  assert.equal(admitted.lease.bytes,GiB);assert.equal(admitted.lease.pid,process.pid);
  assert.deepEqual(lines,['disk: test capture waits for disk: 39.0 GiB free, below the 40.0 GiB floor',lines[1]]);
  assert.deepEqual(capacity.diskWaits(),[]);
  // Two requests at the floor both start: nothing is promised or summed.
  const other=new TemporaryAdmission({path:root,context:{kind:'standalone'},reservedBytes:30*GiB,host:capacity.host,capacity});
  assert.ok(other.attempt({what:'another capture'}));
  admitted.lease.release();
});

test('a filesystem without a declared floor is refused by name',t=>{
  const root=testScratch(t,'disk-undeclared'),env=ownMemory(join(root,'observations'),{disk:{freeBytes:100*GiB,freeInodes:100,mount:'/srv/elsewhere'}});
  assert.throws(()=>new DiskCapacity({env,pool:null}).reading(root),/no disk floor is declared for the filesystem mounted at \/srv\/elsewhere/);
  assert.equal(diskFloor({mount:'/mnt/nts-data'}).floorBytes,40*GiB);
  for(const row of DISK_FLOORS)assert.ok(row.floorBytes<row.lowBytes&&row.lowBytes<row.highBytes,row.mount);
});

test('a pool operation refuses while another has the pool, or tries again while its caller says so',t=>{
  const {root,env}=fixtureCapacity(t,'pool-operation',1000*GiB),dir=join(root,'pool');
  const capacity=new DiskCapacity({env,pool:{dir,git:{root,env}},reclamation:{services:[],ownership:()=>{}}});
  const busy=():never=>{throw Error('busy');},other=GateResource.tryAcquire(join(dir,'.operations.lock'));
  assert.ok(other);
  assert.throws(()=>capacity.poolOperation(()=>'ran',busy),/^Error: busy$/);
  let asked=0;
  assert.throws(()=>capacity.poolOperation(()=>'ran',busy,()=>++asked<3),/^Error: busy$/);
  assert.equal(asked,3);
  assert.equal(capacity.poolOperation(()=>'ran',busy,()=>{other.close();return true;}),'ran');
});

test('bind aliases share their observed device floor but retain distinct mount identities',()=>{
  const info=[
    '22 1 259:2 / / rw - ext4 /dev/root rw',
    '30 22 259:3 / /mnt/nts-data rw - ext4 /dev/data rw',
    '31 22 0:5 / /mnt/data\\040elsewhere rw - tmpfs tmpfs rw',
    '32 22 259:3 /pool /home/u/.cache/nts-pool rw - ext4 /dev/data rw',
  ].join('\n');
  const data=diskMount('/mnt/nts-data/pool', '259:3', info);
  const alias=diskMount('/home/u/.cache/nts-pool/3', '259:3', info);
  assert.equal(data.mount,'/mnt/nts-data');
  assert.equal(alias.mount,'/home/u/.cache/nts-pool');
  assert.equal(data.mountIdentity?.device,alias.mountIdentity?.device);
  assert.notEqual(data.mountIdentity?.id,alias.mountIdentity?.id);
  assert.equal(diskFloor(alias),diskFloor(data));
  assert.equal(diskMount('/mnt/nts-database','259:2',info).mount,'/');
  assert.throws(()=>diskFloor(diskMount('/mnt/data elsewhere/x','0:5',info)),/no disk floor .* \/mnt\/data elsewhere/);
  assert.throws(()=>diskMount('/home/u/.cache/nts-pool/3','259:2',info),/disk mount does not match st_dev/);
});

test('ENOSPC is classified by an error\'s structure or a process\'s own error output, never a message that quotes it',()=>{
  const enospc=Object.assign(Error('ENOSPC: no space left on device, write'),{code:'ENOSPC',errno:-28});
  assert.equal(diskFull(enospc),true);
  assert.equal(diskFull({errno:-28}),true);
  assert.equal(diskFull(new AggregateError([Error('other'),enospc])),true);
  assert.equal(diskFull(Error('capture failed',{cause:enospc})),true);
  for(const text of ['error: failed to write: No space left on device (os error 28)','Error: ENOSPC: no space left on device, write','could not compile: No space left on device'])assert.equal(diskFull(text),true,text);
  assert.equal(diskFull('write /x: ENOSPC'),false,'the bare token is no evidence: test names and assertions carry it');
  // A message is another process's words: the classifier's own test output, say.
  assert.equal(diskFull(Error('expected output: No space left on device')),false);
  for(const text of ['os error 280','Permission denied (os error 13)','space left on device: plenty'])assert.equal(diskFull(text),false,text);
  assert.equal(diskFull(undefined),false);
  const error=new DiskFullError(enospc);
  assert.equal(error.kind,'disk-full');assert.equal(instrumentPolicy(error.kind)?.disposition,'retry');
});

test('an ENOSPC that reaches a command entry publishes a disk-full instrument',t=>{
  const root=testScratch(t,'disk-full-entry'),module=join(root,'fill.ts'),receipt=join(root,'receipt.json');
  const entry=new URL('../differential/command-entry/main.ts',import.meta.url).href;
  writeFileSync(module,`import {runAsCommand} from ${JSON.stringify(entry)};\nrunAsCommand(import.meta.url,()=>{throw Object.assign(Error('ENOSPC: no space left on device, write'),{code:'ENOSPC',errno:-28});});\n`);
  const ran=spawnSync(process.execPath,[module],{env:testEnvironment({NTS_GATE_STEP_RESULT:receipt,NTS_GATE_STEP:'tooling',NTS_GATE_STEP_ATTEMPT:'a1'}),encoding:'utf8'});
  assert.notEqual(ran.status,0);
  const instrument=readStepInstrument(receipt,'tooling','a1');
  assert.equal(instrument?.kind,'disk-full');assert.equal(instrument?.verdict,'INSTRUMENT');
});

test('a wait record whose owner is gone expires, a live one stays, and an unobservable owner is a host fault',t=>{
  const root=testScratch(t,'disk-wait-owners'),env=ownMemory(join(root,'observations'),{disk:{freeBytes:41*GiB,freeInodes:100}}),capacity=new DiskCapacity({env,pool:null});
  const row=(id:string,pid:number,identity:string)=>({id,pid,identity,cgroup:'/fixture',path:join(root,id),bytes:GiB,what:id,since:new Date(0).toISOString(),freeBytes:41*GiB,floorBytes:40*GiB,holders:[]});
  const live=row('live',process.pid,processIdentity(process.pid)!),reused=row('reused',process.pid,processIdentity(process.pid)+'-wrong-birth');
  writeFileSync(capacity.waitStateFile,JSON.stringify({version:1,waits:[live,reused]}));
  assert.deepEqual(capacity.diskWaits().map(wait=>wait.id),['live']);
  writeFileSync(capacity.waitStateFile,JSON.stringify({version:1,waits:[{...live,holders:'none'}]}));
  assert.throws(()=>capacity.diskWaits(),/invalid temporary disk wait/);
  writeFileSync(capacity.waitStateFile,'{"version":2,"future":"keep"}\n');
  assert.throws(()=>capacity.diskWaits(),/version/);
});

test('fixture capacity cannot discover the account pool, and its grant is complete',t=>{
  const root=testScratch(t,'disk-capability'),env=ownMemory(join(root,'observations'));
  assert.deepEqual(JSON.parse(readFileSync(env[DISK_CAPACITY]!,'utf8')),{version:1,pool:null});
  const capacity=new DiskCapacity({env:{...env,NTS_TEST_ENVIRONMENT:'1'}});
  assert.equal(capacity.pool,null);assert.equal(capacity.reclaim(root),null);
  assert.throws(()=>new DiskCapacity({env:{...env,NTS_TEST_ENVIRONMENT:'',NTS_DISK_CAPACITY:undefined}}),/fixture has no NTS_DISK_CAPACITY/);
});

test('no production module keeps a disk promise, claim or forecast',()=>{
  const tooling=new URL('..',import.meta.url).pathname,found:string[]=[];
  const walk=(dir:string)=>{for(const entry of readdirSync(dir,{withFileTypes:true})){
    const path=join(dir,entry.name);
    if(entry.isDirectory()){if(entry.name!=='node_modules')walk(path);continue;}
    if(!/\.(ts|mjs|cjs|js)$/.test(entry.name)||/\.test\.|test-|fixture/.test(entry.name))continue;
    if(/\.(beginBuild|tryTemporary|heldTemporary|buildSnapshot|poolSnapshot|activeLeases)\(|coldBuildForecast|cold-inner\.json|\.disk-builds\.json/.test(readFileSync(path,'utf8')))found.push(relative(tooling,path));
  }};
  walk(tooling);
  assert.deepEqual(found,[]);
});
