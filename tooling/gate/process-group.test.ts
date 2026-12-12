import {test} from 'node:test';
import assert from 'node:assert/strict';
import {assertProcessGroupIdentity,assertObservedGroupEmpty,assertSignalTarget,liveSignalTargets,ownedProcessGroup,ownedScopeMember,type ProcessGroupObservations,type SignalTargetObservations} from './process-group.ts';
import {userManagerPids,userManagerScope} from './host-observations.ts';
import {processStat,readProcessStats,readProcessStat} from '../differential/process-stat/main.ts';
import {spawn} from 'node:child_process';
import {once} from 'node:events';
import {existsSync,mkdirSync,readFileSync,writeFileSync} from 'node:fs';
import {createHash} from 'node:crypto';
import {ownMemory} from './test-memory.ts';
import {join} from 'node:path';
import {pathToFileURL} from 'node:url';
import {copyModuleClosure} from './module-closure-fixture.ts';
import {testScratch} from './test-scratch.ts';
import {processActivity} from './active-process.ts';
import {fixtureEnvironment} from './test-environment.ts';

test('a spawn-owned group keeps its birth identity and tolerates its exited leader',()=>{
  const birth={group:71,session:71,started:190};
  assert.doesNotThrow(()=>assertProcessGroupIdentity(71,birth,{...birth}));
  assert.doesNotThrow(()=>assertProcessGroupIdentity(71,birth,undefined));
});

test('a reused PID, a changed group and a changed session independently refuse signalling',()=>{
  const birth={group:71,session:71,started:190};
  for(const current of [{...birth,started:191},{...birth,group:72},{...birth,session:72}])
    assert.throws(()=>assertProcessGroupIdentity(71,birth,current),/refusing to stop a changed command group/);
});

test('a failed boot observation remains inside acquisition cleanup and joins its own spawned child',async t=>{
  const stage=testScratch(t,'group-boot-failure');copyModuleClosure(['tooling/gate/process-group.ts'],stage);
  const file=join(stage,'tooling/gate/process-group.ts'),source=readFileSync(file,'utf8');
  const anchor=source.split('\n').find(line=>line.startsWith('const bootIdentity='));assert.ok(anchor);
  assert.equal(source.split(anchor).length,2);
  writeFileSync(file,source.replace(anchor,"const bootIdentity=()=>{throw Error('controlled boot observation failure');};"));
  const {ownedProcessGroup}:typeof import('./process-group.ts')=await import(pathToFileURL(file).href);
  const child=spawn(process.execPath,['--input-type=module','-e',`import {watch} from 'node:fs';watch(${JSON.stringify(stage)},()=>{});`],{detached:true,env:fixtureEnvironment(t),stdio:'ignore'});
  const closed=once(child,'close'),kill=child.kill.bind(child),signals:(NodeJS.Signals|number|undefined)[]=[];
  child.kill=signal=>{signals.push(signal);return kill(signal);};
  t.after(async()=>{if(child.exitCode===null&&child.signalCode===null)kill('SIGKILL');await closed;});
  assert.throws(()=>ownedProcessGroup(child),/controlled boot observation failure/);
  assert.deepEqual(signals,['SIGKILL'],'the acquisition owner must clean its own child before throwing');
  assert.deepEqual(await closed,[null,'SIGKILL']);
});

const boot='11111111-1111-1111-1111-111111111111';
const birth={version:1,pid:71,started:190,boot};
function stat(pid:number,{group=71,session=71,started=190,state='S'}={}){
  const fields=Array<string>(20).fill('0');fields[0]=state;
  for(const [at,value] of [[1,1],[2,group],[3,session],[11,5],[12,7],[13,11],[14,13],[19,started]])fields[at!]=String(value);
  return `${pid} (a name with ) in it) ${fields.join(' ')}`;
}
function supplied(rows:ReadonlyMap<number,readonly (string|Error)[]>){
  const reads:number[]=[],counts=new Map<number,number>();
  const observations:ProcessGroupObservations={boot:()=>boot,pids:()=>rows.keys(),stat:pid=>{
    reads.push(pid);const at=counts.get(pid)??0;counts.set(pid,at+1);
    const values=rows.get(pid);assert.ok(values,'unexpected pid '+pid);
    const value=values[Math.min(at,values.length-1)];assert.notEqual(value,undefined);
    if(value instanceof Error)throw value;return value!;
  }};
  return {observations,reads};
}
const absent=(code='ENOENT')=>Object.assign(Error('controlled absent stat'),{code});

for(const short of ['', '72 (exiting) R', 'no comm delimiter'])for(const code of ['ENOENT','ESRCH']){
  test(`a malformed exit stat is rechecked after the scan and skipped only when gone: ${JSON.stringify(short)} ${code}`,()=>{
    const f=supplied(new Map([[72,[short,absent(code)]],[73,[stat(73,{group:81})]]]));
    assert.doesNotThrow(()=>assertObservedGroupEmpty(birth,f.observations));
    assert.deepEqual(f.reads,[72,73,72]);
    const single=supplied(new Map([[72,[short,absent(code)]]]));
    assert.equal(readProcessStat(72,single.observations.stat),undefined);assert.deepEqual(single.reads,[72,72]);
  });
}

test('persistent malformed live records fail with pid and both raw observations',()=>{
  const first=stat(72).replace(' 5 7 ',' bad 7 '),second=stat(72).replace(' 5 7 ',' worse 7 ');
  assert.notEqual(first,stat(72));
  for(const pair of [[first,second],['',''],['72 (short) R','72 (still short) R']]){
    const f=supplied(new Map([[72,pair],[73,[stat(73,{group:81})]]]));
    assert.throws(()=>assertObservedGroupEmpty(birth,f.observations),error=>{
      assert.ok(error instanceof Error);assert.match(error.message,/invalid process 72 stat after recheck/);
      for(const raw of pair)assert.ok(error.message.includes(JSON.stringify(raw)));return true;
    });
    assert.deepEqual(f.reads,[72,73,72]);
  }
});

for(const first of [undefined,'',stat(72).replace(' 5 7 ',' bad 7 ')]){
  test(`a usable live group member still blocks drain after ${first===undefined?'one read':'a malformed read'}`,()=>{
    const f=supplied(new Map([[72,first===undefined?[stat(72)]:[first,stat(72)]]]));
    assert.throws(()=>assertObservedGroupEmpty(birth,f.observations),/owned command group 71 has not drained: live member 72/);
    assert.deepEqual(f.reads,first===undefined?[72]:[72,72]);
  });
}

test('a recovered reused pid is assessed with its new group and start',()=>{
  for(const group of [71,81]){
    const f=supplied(new Map([[72,[stat(72).replace(' 5 7 ',' bad 7 '),stat(72,{group,started:191})]]]));
    if(group===71)assert.throws(()=>assertObservedGroupEmpty(birth,f.observations),/live member 72/);
    else assert.doesNotThrow(()=>assertObservedGroupEmpty(birth,f.observations));
    assert.deepEqual(f.reads,[72,72]);
  }
});

test('drain excludes dead, unrelated, older and other-boot processes',()=>{
  const f=supplied(new Map([[72,[stat(72,{state:'Z'})]],[73,[stat(73,{state:'X'})]],[74,[stat(74,{session:81})]],[75,[stat(75,{started:189})]]]));
  assert.doesNotThrow(()=>assertObservedGroupEmpty(birth,f.observations));
  assert.deepEqual(f.reads,[72,73,74,75]);
  assert.doesNotThrow(()=>assertObservedGroupEmpty({...birth,boot:'22222222-2222-2222-2222-222222222222'},{boot:()=>boot,pids:()=>{throw Error('must not scan');},stat:()=>{throw Error('must not read');}}));
});

test('unexpected stat read failures are named and never certify idle',()=>{
  for(const rows of [[Object.assign(Error('denied'),{code:'EACCES'})],['',Object.assign(Error('denied'),{code:'EPERM'})]]){
    const f=supplied(new Map([[72,rows]]));
    assert.throws(()=>assertObservedGroupEmpty(birth,f.observations),/cannot read process 72 stat.*denied/);
  }
});

test('the shared parser preserves activity shape and owned-process failures',()=>{
  const text=stat(72,{state:'R'}),record=processStat(text);
  assert.deepEqual(record,{parent:1,group:71,session:71,cpu:36,own:12,started:190,busy:true,live:true,state:'R',comm:'a name with ) in it'});
  assert.deepEqual(processActivity(text),{parent:1,group:71,session:71,cpu:36,own:12,started:190,busy:true});
  for(const malformed of ['',stat(72).replace(' 190',' 1e3'),stat(72).replace(' S ',' ? ')]){
    assert.throws(()=>processStat(malformed),/invalid process activity/);
    assert.throws(()=>processActivity(malformed),/invalid process activity/);
  }
  const f=supplied(new Map([[72,['','']],[73,[stat(73)]]])),errors:number[]=[];
  const records=readProcessStats(f.observations.pids(),f.observations.stat,(pid,error)=>{errors.push(pid);assert.match(error.message,/invalid process 72/);});
  assert.deepEqual(errors,[72]);assert.deepEqual([...records.keys()],[73]);
});

test('lock and gate-root owners cannot reclaim a persistently malformed live pid',async t=>{
  const stage=testScratch(t,'shared-stat-owners');
  copyModuleClosure(['tooling/landing/lock.ts','tooling/gate/scopes/run-owner.ts','tooling/gate/disk-capacity.ts','tooling/gate/binary-pins.ts'],stage);
  const file=join(stage,'tooling/differential/process-stat/main.ts'),source=readFileSync(file,'utf8');
  const anchor=source.split('\n').find(line=>line.startsWith('export const liveProcessStat:'));assert.ok(anchor);
  writeFileSync(file,source.replace(anchor,`export const liveProcessStat:StatReader=pid=>{if(pid===72)return '72 (malformed live) S';if(pid===73)throw Object.assign(Error('gone'),{code:'ESRCH'});if(pid===74)throw Object.assign(Error('controlled denied stat'),{code:'EACCES'});return String(pid)+${JSON.stringify(stat(71).slice(2))};};`));
  const runnerFile=join(stage,'tooling/gate/scopes/run-owner.ts'),runnerSource=readFileSync(runnerFile,'utf8');
  const runnerAnchor=runnerSource.split('\n').find(line=>line.startsWith('const boot ='));assert.ok(runnerAnchor);
  writeFileSync(runnerFile,runnerSource.replace(runnerAnchor,`const boot = () => ${JSON.stringify(boot)};`));
  const lockFile=join(stage,'tooling/landing/lock.ts'),lockSource=readFileSync(lockFile,'utf8');
  const bootLine=lockSource.split('\n').find(line=>line.includes('readFileSync(')&&line.includes('boot_id'));assert.ok(bootLine);
  writeFileSync(lockFile,lockSource.replace(bootLine,`    if(pid===75)throw Error('controlled boot observation failure');\n${bootLine}`));
  const {HostStateError}:typeof import('./host-state.ts')=await import(pathToFileURL(join(stage,'tooling/gate/host-state.ts')).href);
  const lock:typeof import('../landing/lock.ts')=await import(pathToFileURL(join(stage,'tooling/landing/lock.ts')).href);
  const {DiskCapacity}:typeof import('./disk-capacity.ts')=await import(pathToFileURL(join(stage,'tooling/gate/disk-capacity.ts')).href);
  const pins:typeof import('./binary-pins.ts')=await import(pathToFileURL(join(stage,'tooling/gate/binary-pins.ts')).href);

  for(const pid of [72,74,75]){
    const failure=(error:unknown)=>{
      assert.ok(error instanceof HostStateError);assert.equal(error.kind,'tooling-setup');
      assert.match(error.message,new RegExp('cannot observe process identity '+pid));
      assert.ok(error.cause instanceof Error);
      assert.match(String(error.cause),pid===72?/invalid process 72 stat after recheck/:pid===74?/controlled denied stat/:/controlled boot observation failure/);
      return true;
    };
    assert.throws(()=>lock.processIdentity(pid),failure);
    const held=join(stage,'held-'+pid),owner=`${boot} ${pid} 190\n`;
    writeFileSync(held,owner);
    for(const action of [()=>lock.holder(held),()=>lock.acquire(held)]){
      assert.throws(action,failure);assert.equal(readFileSync(held,'utf8'),owner);
    }
    const unpublished=join(stage,'unpublished-'+pid),candidate=unpublished+'.'+pid+'.'+boot;
    writeFileSync(candidate,'unpublished owner');assert.throws(()=>lock.acquire(unpublished),failure);
    assert.equal(readFileSync(candidate,'utf8'),'unpublished owner');assert.equal(existsSync(unpublished),false);

    const env=ownMemory(join(stage,'capacity-'+pid),{disk:{freeBytes:60*2**30,freeInodes:100}}),capacity=new DiskCapacity({env,pool:null});
    const target=join(stage,'waiting-'+pid),identity=`${boot} ${pid} 190`;
    const waits=JSON.stringify({version:1,waits:[{id:'held',pid,identity,cgroup:'/fixture',path:target,bytes:1,what:'a wait',since:new Date(0).toISOString(),freeBytes:0,floorBytes:40*2**30,holders:[]}]});
    writeFileSync(capacity.waitStateFile,waits);
    assert.throws(()=>capacity.diskWaits(),failure);
    assert.equal(readFileSync(capacity.waitStateFile,'utf8'),waits);

    const root=join(stage,'pins-'+pid),retained=join(root,'a'.repeat(64)),holder=join(retained,'holders',boot+'.json');
    mkdirSync(join(retained,'holders'),{recursive:true});writeFileSync(join(retained,'nts'),'held compiler');
    const holderBytes=JSON.stringify({version:1,run:stage,token:boot,pid,identity});writeFileSync(holder,holderBytes);
    for(let n=0;n<12;n++){
      const dir=join(root,String(n).padStart(64,'0'));mkdirSync(dir);writeFileSync(join(dir,'nts'),'old compiler');
    }
    const source=join(stage,'compiler-'+pid);writeFileSync(source,'new compiler');
    const pin=pins.pinBinaries({root,hash:createHash('sha256').update('new compiler').digest('hex'),run:stage,binaries:{nts:source},now:()=>0,wallNow:()=>0});
    try{
      assert.equal(readFileSync(holder,'utf8'),holderBytes);assert.equal(readFileSync(join(retained,'nts'),'utf8'),'held compiler');
      assert.ok(pins.binaryPinDiagnostics(root).warnings.some(line=>line.includes('process identity '+pid)));
      assert.ok(Array.from({length:12},(_,n)=>join(root,String(n).padStart(64,'0'))).some(dir=>!existsSync(dir)),'retention must still reclaim unheld controls');
    }finally{pin.release();}
  }
  assert.equal(lock.processIdentity(73),null);
  const {reapRunOwner}:typeof import('./scopes/run-owner.ts')=await import(pathToFileURL(runnerFile).href);
  const receipt=join(stage,'owner.json');let reaped=0;
  for(const pid of [72,73]){
    writeFileSync(receipt,JSON.stringify({version:1,nonce:boot,pid,start:'190',boot,slice:'nts-tooling-'+ 'a'.repeat(32)+'.slice'}));
    if(pid===72){assert.throws(()=>reapRunOwner(receipt,()=>{reaped++;}),/invalid process 72 stat after recheck/);assert.equal(reaped,0);}
    else{reapRunOwner(receipt,()=>{reaped++;});assert.equal(reaped,1);}
  }
});

// #1288: a fixture's process.kill(process.ppid,'SIGKILL') ran after its parent
// died, so its parent was the user manager. The owner refuses such targets by
// name. Observations are supplied: the manager here is a fake PID.
const MANAGER=4242,PARENT=4100;
const MANAGER_SCOPE='/user.slice/user-1000.slice/user@1000.service/init.scope';
const TARGET_SCOPE='/user.slice/user-1000.slice/user@1000.service/app.slice/fixture.scope';
const targets=(manager:SignalTargetObservations['manager']=()=>({scope:MANAGER_SCOPE,pids:[MANAGER,MANAGER+2]})):SignalTargetObservations=>({
  parent:()=>PARENT,manager,stat:pid=>stat(pid),cgroup:()=>TARGET_SCOPE,
});

test('the signal owner refuses PID 1 and below, the caller\'s parent and the user manager, each by name',()=>{
  for(const pid of [1,0,-1,-4242,Number.NaN,1.5])assert.throws(()=>assertSignalTarget(pid,targets()),/PID 1 and below are never a signal target/,String(pid));
  assert.throws(()=>assertSignalTarget(PARENT,targets()),/refusing to signal PID 4100: it is this process's parent/);
  assert.throws(()=>assertSignalTarget(MANAGER,targets()),/refusing to signal PID 4242: it is the systemd user manager \(\/user\.slice\/user-1000\.slice\/user@1000\.service\/init\.scope\)/);
  assert.throws(()=>assertSignalTarget(MANAGER+2,targets()),/it is the systemd user manager/,'every process of the manager scope');
  assert.doesNotThrow(()=>assertSignalTarget(5000,targets()));
});

test('a caller outside the user manager still refuses PID 1 and its parent, and fails closed without a manager',()=>{
  // The manager's scope comes from the caller's own cgroup, or for a system
  // unit or a login session, from the uid's canonical manager unit.
  assert.equal(userManagerScope('/user.slice/user-1000.slice/user@1000.service/app.slice/tmux-spawn-x.scope',1000),'/user.slice/user-1000.slice/user@1000.service/init.scope');
  assert.equal(userManagerScope('/user.slice/user-1000.slice/user@1000.service',1000),'/user.slice/user-1000.slice/user@1000.service/init.scope');
  assert.equal(userManagerScope('/system.slice/nts-landing.service',1000),'/user.slice/user-1000.slice/user@1000.service/init.scope');
  assert.equal(userManagerScope('/user.slice/user-1001.slice/session-3.scope',1001),'/user.slice/user-1001.slice/user@1001.service/init.scope');
  const missing=targets(()=>{throw Object.assign(Error('host observation cgroup /user.slice/user-1000.slice/user@1000.service/init.scope stat failed: ENOENT'),{code:'ENOENT'});});
  assert.throws(()=>assertSignalTarget(1,missing),/PID 1 and below are never a signal target/);
  assert.throws(()=>assertSignalTarget(PARENT,missing),/it is this process's parent/);
  assert.throws(()=>assertSignalTarget(5000,missing),/refusing to signal PID 5000: cannot establish the user manager's PID: .*ENOENT/);
  assert.throws(()=>assertSignalTarget(5000,targets(()=>({scope:'/x/init.scope',pids:[]}))),/cannot establish the user manager's PID: \/x\/init\.scope names no process/);
});

test('one manager scope reading refuses a member that disappears before the decision ends',()=>{
  const transient=MANAGER+2;
  let scopeReads=0;
  const observations={...targets(()=>({scope:MANAGER_SCOPE,pids:++scopeReads===1?[MANAGER,transient]:[MANAGER]})),
    stat:()=>{throw absent();},
  };
  assert.throws(()=>assertSignalTarget(transient,observations),/it is the systemd user manager/);
  assert.equal(scopeReads,1);
  assert.throws(()=>assertSignalTarget(transient,observations),/refusing to signal PID 4244: the process is no longer live/);
  assert.equal(scopeReads,2);
});

test('a live manager identity refuses even when the scope reader omits its PID',()=>{
  const reads:string[]=[];
  let listed=true;
  const observations={...targets(()=>{
    reads.push('manager');
    return {scope:MANAGER_SCOPE,pids:listed?[MANAGER,MANAGER+2]:[MANAGER+2]};
  }),
    stat:(pid:number)=>{reads.push('stat');assert.equal(pid,MANAGER);return stat(pid);},
    cgroup:(pid:number)=>{reads.push('cgroup');assert.equal(pid,MANAGER);return MANAGER_SCOPE;},
  };
  const refusal=/refusing to signal PID 4242: it is the systemd user manager/;
  assert.throws(()=>assertSignalTarget(MANAGER,observations),refusal);
  listed=false;
  assert.throws(()=>assertSignalTarget(MANAGER,observations),refusal);
  assert.deepEqual(reads,['manager','manager','stat','cgroup','stat']);
});

test('a live unrelated PID needs one manager reading and the same birth on both sides of its cgroup read',()=>{
  const reads:string[]=[];
  const observations={...targets(()=>{reads.push('manager');return {scope:MANAGER_SCOPE,pids:[MANAGER]};}),
    stat:(pid:number)=>{reads.push('stat');assert.equal(pid,5000);return stat(pid);},
    cgroup:(pid:number)=>{reads.push('cgroup');assert.equal(pid,5000);return TARGET_SCOPE;},
  };
  assert.doesNotThrow(()=>assertSignalTarget(5000,observations,190));
  assert.deepEqual(reads,['manager','stat','cgroup','stat']);
});

test('a changed birth, a vanished PID and unreadable process records refuse by name',()=>{
  const pid=5000,live=targets();
  const gone=()=>{throw absent();};
  const denied=()=>{throw Object.assign(Error('controlled read denial'),{code:'EACCES'});};
  assert.throws(()=>assertSignalTarget(pid,{...live,stat:gone}),/refusing to signal PID 5000: the process is no longer live/);
  assert.throws(()=>assertSignalTarget(pid,{...live,stat:denied}),/refusing to signal PID 5000: cannot read its process stat: .*controlled read denial/);
  assert.throws(()=>assertSignalTarget(pid,{...live,cgroup:denied}),/refusing to signal PID 5000: cannot read its cgroup: .*controlled read denial/);
  assert.throws(()=>assertSignalTarget(pid,{...live,cgroup:gone}),/refusing to signal PID 5000: its cgroup entry disappeared/);
  assert.throws(()=>assertSignalTarget(pid,live,189),/refusing to signal PID 5000: its start time changed from 189 to 190/);
  for(const [next,refusal] of [
    [()=>stat(pid,{started:191}),/its start time changed from 190 to 191/],
    [gone,/the process is no longer live/],
  ] as const){
    let replaced=false;
    const observations={...live,stat:()=>replaced?next():stat(pid),cgroup:()=>{replaced=true;return TARGET_SCOPE;}};
    assert.throws(()=>assertSignalTarget(pid,observations,190),refusal);
    assert.ok(replaced);
  }
});

test('signal decisions use the shared recheck for a short process stat',()=>{
  const pid=5000,live=targets();
  const recovered=supplied(new Map([[pid,['',stat(pid)]]]));
  assert.doesNotThrow(()=>assertSignalTarget(pid,{...live,stat:recovered.observations.stat}));
  assert.deepEqual(recovered.reads,[pid,pid,pid]);

  const gone=supplied(new Map([[pid,['',absent()]]]));
  assert.throws(()=>assertSignalTarget(pid,{...live,stat:gone.observations.stat}),/refusing to signal PID 5000: the process is no longer live/);
  assert.deepEqual(gone.reads,[pid,pid]);

  const malformed=supplied(new Map([[pid,['','']]]));
  assert.throws(()=>assertSignalTarget(pid,{...live,stat:malformed.observations.stat}),/refusing to signal PID 5000: cannot read its process stat: .*invalid process 5000 stat after recheck/);
  assert.deepEqual(malformed.reads,[pid,pid]);
});

test('the live manager scope is the one this process runs under, and is never a signal target',()=>{
  const manager=userManagerPids();
  assert.match(manager.scope,/\/user@\d+\.service\/init\.scope$/);
  assert.ok(manager.pids.length>0&&manager.pids.every(pid=>pid>1));
  const parent=process.ppid,observations={...liveSignalTargets,parent:()=>parent,manager:()=>manager};
  const parentRefusal=/it is this process's parent/;
  for(const pid of manager.pids)
    assert.throws(()=>assertSignalTarget(pid,observations),pid===parent?parentRefusal:/it is the systemd user manager/);
  assert.throws(()=>assertSignalTarget(parent,observations),parentRefusal);
});

test('an owned group whose leader is the manager by observation is refused before any signal',async t=>{
  // The child holds on its open stdin until the test's signal ends it.
  const child=spawn(process.execPath,['-e','process.stdin.resume()'],{detached:true,env:fixtureEnvironment(t),stdio:['pipe','ignore','ignore']});
  const closed=once(child,'close');
  const fake=ownedProcessGroup(child,targets(()=>({scope:'/fake/init.scope',pids:[child.pid!]})))!;
  const real=ownedProcessGroup(child)!;
  t.after(async()=>{if(child.exitCode===null&&child.signalCode===null)real.signal('SIGKILL');await closed;});
  assert.throws(()=>fake.signal('SIGKILL'),new RegExp(`refusing to signal PID ${child.pid}: it is the systemd user manager \\(/fake/init\\.scope\\)`));
  assert.equal(child.exitCode,null);assert.equal(child.signalCode,null,'the refused group received nothing');
  assert.equal(real.signal('SIGTERM'),true,'the signal was sent while its leader was live');
  assert.deepEqual(await closed,[null,'SIGTERM']);
});

for(const exit of ['before validation','during validation as a zombie','during validation after cgroup departure'] as const)
test(`a spawn-owned group signals a surviving member when its leader exits ${exit}`,async t=>{
  const stage=testScratch(t,'departed-group-leader');
  let owner=ownedProcessGroup;
  let staleDirectory:{pids:number[];reads:number}|undefined;
  if(exit==='before validation'){
    copyModuleClosure(['tooling/gate/process-group.ts'],stage);
    const file=join(stage,'tooling/gate/process-group.ts'),source=readFileSync(file,'utf8');
    const anchor=source.split('\n').find(line=>line.startsWith('const liveGroupObservations:'));assert.ok(anchor);
    writeFileSync(file,source.replace(anchor,`export const staleDirectory={pids:[],reads:0};
const liveGroupObservations:ProcessGroupObservations={boot:bootIdentity,pids:()=>{staleDirectory.reads++;return staleDirectory.pids;},stat:liveProcessStat};`));
    const staged:typeof import('./process-group.ts')&{staleDirectory:{pids:number[];reads:number}}=await import(pathToFileURL(file).href);
    owner=staged.ownedProcessGroup;
    staleDirectory=staged.staleDirectory;
  }
  const member=`import {watch} from 'node:fs';watch(${JSON.stringify(stage)},()=>{});`;
  const launch=`import {spawn} from 'node:child_process';
    spawn(process.execPath,['--input-type=module','-e',${JSON.stringify(member)}],
      {stdio:['ignore','inherit','inherit']}).unref();`;
  const leader=spawn(process.execPath,['--input-type=module','-e',launch],{detached:true,env:fixtureEnvironment(t),stdio:['ignore','pipe','inherit']});
  const exited=once(leader,'exit'),closed=once(leader,'close'),liveGroup=ownedProcessGroup(leader)!;
  t.after(async()=>{liveGroup.signal('SIGKILL');await closed;});
  if(staleDirectory)staleDirectory.pids.push(liveGroup.pid);
  const reads:string[]=[];
  const observations:SignalTargetObservations={
    ...liveSignalTargets,
    stat:pid=>{
      if(exit==='before validation')return liveSignalTargets.stat(pid);
      reads.push('stat');
      const {started}=liveGroup;
      if(reads.length===1)return stat(pid,{group:pid,session:pid,started,state:'R'});
      if(exit==='during validation as a zombie')return stat(pid,{group:pid,session:pid,started,state:'Z'});
      throw absent();
    },
    cgroup:()=>{
      reads.push('cgroup');
      if(exit==='during validation after cgroup departure')throw absent();
      return TARGET_SCOPE;
    },
  };
  const group=owner(leader,observations)!;
  assert.deepEqual(await exited,[0,null]);
  // The stale listing contains only the departed PID. The successor still
  // holds both the PGID and the pipe after the leader exits.
  assert.throws(()=>liveGroup.assertEmpty(),/has not drained: live member/);
  assert.equal(group.signal('SIGTERM'),false,'a send to the leftover member is no send to the leader');
  if(staleDirectory)assert.equal(staleDirectory.reads,0,'a process scan cannot suppress an owned group send');
  else assert.deepEqual(reads,['stat','cgroup','stat']);
  assert.deepEqual(await closed,[0,null]);
});

test('a scope member owner needs a started scope that holds the PID',()=>{
  for(const scope of ['/user.slice/user-1000.slice/user@1000.service/init.scope','/user.slice/user-1000.slice/user@1000.service','relative.scope','/a/../b.scope','/user.slice/user-1000.slice'])
    assert.throws(()=>ownedScopeMember(scope,5000,targets()),/not a started scope or service/,scope);
  assert.throws(()=>ownedScopeMember('/user.slice/user-1000.slice/user@1000.service/app.slice/nts-not-mine.scope',process.pid,targets()),/not a live member of/);
  assert.throws(()=>ownedScopeMember('/user.slice/user-1000.slice/user@1000.service/app.slice/nts-not-mine.scope',MANAGER,targets()),/it is the systemd user manager/);
});
