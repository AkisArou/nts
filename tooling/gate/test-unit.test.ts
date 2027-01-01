import assert from 'node:assert/strict';
import test from 'node:test';
import {randomUUID} from 'node:crypto';
import {existsSync,mkdirSync,readFileSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {gateCpus,inheritedCpus} from './affinity.ts';
import {fixtureEnvironment} from './test-environment.ts';
import {startTestUnit,spawnTestUnit,testUnitPriority,testUserManager} from './test-unit.ts';
import {fixtureUnitObservation,TestUnitBudget,type UnitState,type UnitWork} from './test-unit-guard.ts';
import {CgroupDeparted,CgroupObservations} from './host-observations.ts';
import {toolingSliceArgs} from './tooling-slice.ts';
import {testScratch} from './test-scratch.ts';
import {spawnTest,TEST_HANG_MS,waitFor} from './test-wait.ts';

const idle:UnitWork={cpuUsec:0,pressureUsec:0,runnable:false,blocked:[]};
const idleWithPressure={...idle,pressureUsec:1};

test('fixture budgets charge all cgroup CPU and excuse runnable starvation',()=>{
  const budget=new TestUnitBudget(3,0,10);
  assert.equal(budget.sample(120_000,0,{...idle,runnable:true}),undefined);
  assert.equal(budget.sample(240_000,0,{...idle,pressureUsec:1}),undefined);
  assert.equal(budget.sample(240_009,0,idleWithPressure),undefined);
  assert.equal(budget.sample(240_010,0,{...idleWithPressure,cpuUsec:3_100_000}),
    'aggregate CPU bound of 3 CPU seconds exceeded (3.100 CPU seconds used)');
});

test('output renews a stalled fixture, and uninterruptible work has a finite window',()=>{
  const sleeping=new TestUnitBudget(3,0,10);
  assert.equal(sleeping.sample(10,1,idle),undefined);
  assert.equal(sleeping.sample(20,1,idle),'no progress for 10 ms');
  const blocked=new TestUnitBudget(3,0,10),work={...idle,blocked:['PID 42 wchan io_schedule']};
  assert.equal(blocked.sample(10,0,work),undefined);
  assert.equal(blocked.sample(19,0,work),undefined);
  assert.equal(blocked.sample(20,0,work),'stuck uninterruptible for 20 ms (PID 42 wchan io_schedule)');
  assert.equal(blocked.sample(22,0,{...work,cpuUsec:100}),undefined);
  assert.equal(blocked.sample(42,0,{...work,cpuUsec:100}),'stuck uninterruptible for 20 ms (PID 42 wchan io_schedule)');
  assert.throws(()=>blocked.sample(43,0,idle),/cgroup CPU counters moved backwards/);
});

test('fixture unit observations refuse lost counters and changed or live-but-missing cgroups',()=>{
  const unit='wiring.scope',group='/owned/'+unit;
  const acquired={group,device:'17',inode:'28'};
  let identity:typeof acquired|undefined=acquired;
  let manager:UnitState={group,activeState:'active',loadState:'loaded'};
  let available=true;
  const observation=fixtureUnitObservation(unit,group,()=>manager,{
    identity:()=>identity,populated:()=>1,work:()=>{
      if(!available)throw Error('cannot read owned cpu.stat');
      return idle;
    },
  });
  assert.ok(observation);
  assert.deepEqual(observation.sample(),idle);
  available=false;
  assert.throws(()=>observation.sample(),/cannot read owned cpu.stat/);
  identity={...acquired,inode:'29'};
  assert.throws(()=>observation.sample(),/wiring.scope cgroup identity changed/);
  identity=undefined;
  assert.throws(()=>observation.sample(),/wiring.scope cgroup path is missing while its unit remains live/);
  for(const activeState of ['failed','deactivating']){
    manager={group,activeState,loadState:'loaded'};
    assert.equal(observation.sample(),undefined,'a terminal handoff supplies no work sample');
  }
  manager={group:'',activeState:'active',subState:'exited',loadState:'loaded'};
  assert.equal(observation.sample(),undefined,'a completed RemainAfterExit service supplies no live CPU sample');
  manager={group:'/foreign/wiring.scope',activeState:'failed',loadState:'loaded'};
  assert.throws(()=>observation.sample(),/wiring.scope cgroup manager changed groups/);
  manager={group:'',activeState:'inactive',loadState:'not-found'};
  assert.equal(observation.sample(),undefined);
});

test('constructed wall-runtime properties are refused before contacting the manager',()=>{
  const property=['RuntimeMax','Sec'].join('');
  const args=['--unit=unused-test-fixture','--property='+property+'=120s','true'];
  assert.throws(()=>spawnTestUnit(args),/shared CPU and inactivity guard/);
});

test('fixture services inherit the test priority and require a reason for overrides',()=>{
  assert.deepEqual(testUnitPriority(['--unit=fixture','--wait'],5),['--property=Nice=5']);
  assert.deepEqual(testUnitPriority(['--unit=fixture'],0),['--property=Nice=0']);
  // These options exercise the accepted override spellings without launching a unit.
  for(const named of [['--property=Nice=19'],['-p','Nice=19'],['--property','Nice=10'],['-p=Nice=10'],['-pNice=3']]){
    const options=['--unit=fixture',...named];
    assert.throws(()=>testUnitPriority(options,5),/explicit Nice property requires a niceReason/);
    assert.throws(()=>testUnitPriority(options,5,' '),/explicit Nice property requires a niceReason/);
    assert.deepEqual(testUnitPriority(options,5,'exercises explicit priority parsing'),[],named.join(' '));
  }
  const args=['--unit=unused-test-fixture','--property=Nice=10','true'];
  assert.throws(()=>spawnTestUnit(args),/explicit Nice property requires a niceReason/);
  assert.throws(()=>startTestUnit(args),/explicit Nice property requires a niceReason/);
  assert.deepEqual(testUnitPriority(['--unit=fixture','--scope'],5),[]);
});

function showUnit(unit:string,env:NodeJS.ProcessEnv){
  return testUserManager('systemctl',['show',unit,'-p','LoadState','-p','ActiveState','-p','Transient'],{env}).stdout;
}

function holderReleased(unit:string,env:NodeJS.ProcessEnv):boolean{
  // show loads an implicit inactive slice even when its transient
  // definition has already been collected.
  const state=showUnit(unit,env);
  return /^ActiveState=inactive$/m.test(state)&&/^Transient=no$/m.test(state);
}

for(const [kind,ranked] of [['start-only',true],['start-only',false],['waited service',false],['scope',true]] as const)test(
  `a ${kind} fixture in the ${ranked?'agent rank':'default slice'} stops with its caller`,async t=>{
  const root=testScratch(t,'fixture-caller'),ready=join(root,'ready'),holderPath=join(root,'holder.json'),env=fixtureEnvironment(t);
  const owner=`nts-test-unit-owner-${randomUUID()}.service`;
  const member=`nts-test-unit-member-${randomUUID()}.${kind==='scope'?'scope':'service'}`;
  const sliceArgs=ranked?toolingSliceArgs({},'agent'):[];
  const prefix=ranked?['taskset','-c',gateCpus(inheritedCpus())]:['taskset','-c','0-3,6-31'];
  const serviceArgs=kind==='waited service'?['--wait','--pipe','-p','CPUAffinity=0-3 6-31','-p','LimitCORE=0','-p',`TimeoutStopSec=${TEST_HANG_MS}ms`]:
    kind==='scope'?['--scope']:['-p','LimitCORE=0'];
  const payload=`import {watch,writeFileSync} from 'node:fs';
const [root,ready]=process.argv.slice(1);
watch(root,()=>{});
writeFileSync(ready,'ready');`;
  const source=`
import {watch} from 'node:fs';
import {durableRecord} from ${JSON.stringify(new URL('./durable-record.ts',import.meta.url).href)};
import {spawnTestUnit,startTestUnit} from ${JSON.stringify(new URL('./test-unit.ts',import.meta.url).href)};
const [member,root,ready,holderPath]=process.argv.slice(1);
const args=[...${JSON.stringify(sliceArgs)}, '--unit='+member, '--collect', '--quiet', ...${JSON.stringify(serviceArgs)},
  ...${JSON.stringify(prefix)},'prlimit','--core=0',process.execPath,'--input-type=module','-e',${JSON.stringify(payload)},root,ready];
${kind==='start-only'?`
const ran=spawnTestUnit(args);
if(ran.status!==0)throw Error(ran.stderr);
watch(root,()=>{});
`:`
const run=startTestUnit(args);
durableRecord(holderPath,{holder:run.holder});
const ran=await run.ended;
throw Error('fixture exited before its caller was killed: '+ran.status+' '+ran.stderr);
`}
`;
  const run=startTestUnit([`--unit=${owner}`,'--collect','--quiet','--wait','--pipe','-p','LimitCORE=0',
    process.execPath,'--input-type=module','-e',source,member,root,ready,holderPath],{env});
  const ctl=(...args:string[])=>testUserManager('systemctl',args,{env});
  const show=()=>ctl('show',member,'-p','ActiveState','-p','LoadState','-p','Slice','-p','BindsTo','-p','After').stdout;
  let holder:string|undefined;
  try{
    await waitFor(member+' to enter',()=>{
      if(!existsSync(ready))return false;
      if(kind==='start-only')return true;
      try{
        const receipt=JSON.parse(readFileSync(holderPath,'utf8')) as {holder?:string};
        assert.ok(typeof receipt.holder==='string'&&receipt.holder,'the fixture published its accounting slice name');
        holder=receipt.holder;
        return true;
      }catch(error){
        if((error as NodeJS.ErrnoException).code==='ENOENT')return false;
        throw error;
      }
    },{stopped:run.stopped});
    const active=show();
    assert.match(active,/^ActiveState=active$/m);
    assert.ok(active.split('\n').includes(ranked?'Slice=nts-ragentjob.slice':'Slice=app.slice'),active);
    const killed=ctl('kill','--kill-whom=main','--signal=SIGKILL',owner);
    assert.equal(killed.status,0,killed.stderr);
    const ended=await run.ended;
    assert.notEqual(ended.status,0);
    assert.deepEqual(ended.terminal?.service,{result:'signal',code:2,status:9});
    assert.ok(active.split('\n').includes('BindsTo='+owner),active);
    assert.ok(active.split('\n').find(line=>line.startsWith('After='))?.slice(6).split(' ').includes(owner),active);
    await waitFor(member+' to unload with its caller',()=>{
      const state=show();
      return /^LoadState=not-found$/m.test(state)&&/^ActiveState=inactive$/m.test(state);
    });
    if(kind!=='start-only'){
      const accountingSlice=holder;
      assert.ok(accountingSlice);
      await waitFor(accountingSlice+' to unload with its caller',()=>holderReleased(accountingSlice,env));
    }
  }finally{
    ctl('stop',member,owner);
    await run.ended;
  }
});

for(const scope of [false,true])for(const mode of ['while live','at terminal handoff','after ENODEV on an acquired CPU sample'])test(
  `the ${scope?'scope':'service'} guard charges finite workers ${mode}`,async t=>{
  const env=fixtureEnvironment(t),unit=`nts-test-unit-cpu-${randomUUID()}.${scope?'scope':'service'}`;
  t.after(()=>testUserManager('systemctl',['stop',unit],{env}));
  const root=testScratch(t,'unit-cpu'),completed=join(root,'completed');
  const release=mode.startsWith('after ENODEV')?join(root,'release'):'';
  const cpu=gateCpus(inheritedCpus()).split(',').at(-1)!.split('-').at(-1)!;
  const worker=`import {hostObservations} from ${JSON.stringify(new URL('./host-observations.ts',import.meta.url).href)};
const host=hostObservations({});
let used=host.ownCpu();
while(used.userUsec+used.systemUsec<750000)used=host.ownCpu();`;
  const barrier=`import {existsSync} from 'node:fs';
import {waitFor} from ${JSON.stringify(new URL('./test-wait.ts',import.meta.url).href)};
await waitFor('the first CPU sample',()=>existsSync(process.argv[1]));`;
  const args=[...toolingSliceArgs(env,'agent'),`--unit=${unit}`,'--collect','--quiet',
    ...(scope?['--scope']:['--wait','--pipe','-p','LimitCORE=0']),
    'taskset','-c',cpu,'sh','-c','if [ -n "$5" ]; then "$1" --input-type=module -e "$4" "$5" || exit $?; fi; for slot in 1 2 3 4; do "$1" --input-type=module -e "$2" & done; wait; : > "$3"',
    'aggregate',process.execPath,worker,completed,barrier,release];
  const waitForTerminal=(group='')=>{
    // Keep this supervisor out of the event loop until the finite work and
    // systemd's terminal transition have both happened.
    const observed=spawnTest(process.execPath,['--input-type=module','-e',`
import {existsSync} from 'node:fs';
import {waitFor} from ${JSON.stringify(new URL('./test-wait.ts',import.meta.url).href)};
import {testUserManager} from ${JSON.stringify(new URL('./test-unit.ts',import.meta.url).href)};
import {testEnvironment} from ${JSON.stringify(new URL('./test-environment.ts',import.meta.url).href)};
import {cgroupIdentity} from ${JSON.stringify(new URL('./scopes/step-scope.ts',import.meta.url).href)};
const [unit,completed,group]=process.argv.slice(1);
const env=testEnvironment();
await waitFor('the finite workload and terminal unit state',()=>existsSync(completed)&&
  /^ActiveState=(inactive|failed)$/m.test(testUserManager('systemctl',['show',unit,'-p','ActiveState'],{env}).stdout)&&
  (!group||cgroupIdentity(group)===undefined));
`,unit,completed,group],{env,encoding:'utf8'});
    assert.equal(observed.status,0,observed.stderr);
  };
  let classified=false;
  if(release){
    const observe=CgroupObservations.prototype.observe;
    t.mock.method(CgroupObservations.prototype,'observe',function<T>(this:CgroupObservations,group:string,operation:string,read:()=>T):T{
      if(operation!=='cpu.stat'||!group.endsWith('/'+unit))return observe.call(this,group,operation,read) as T;
      // The guard has opened the acquired cgroup. Let the workload finish
      // and the kernel remove it before the counter read returns.
      writeFileSync(release,'read started');
      waitForTerminal(group);
      const gone=Object.assign(Error('cgroup removed during cpu.stat read'),{code:'ENODEV'});
      try{return observe.call(this,group,operation,()=>{throw gone;}) as T;}
      catch(error){
        classified=error instanceof CgroupDeparted&&error.group===group&&error.cause===gone;
        throw error;
      }
    });
  }
  const run=startTestUnit(args,{env,cpuAllowance:{seconds:1.6,reason:'Four finite workers each use less than one CPU second'}});
  if(mode==='at terminal handoff')waitForTerminal();
  await assert.rejects(run.ended,new RegExp(`fixture unit ${unit}: aggregate CPU bound of 1.6 CPU seconds exceeded`));
  if(release)assert.ok(classified,'ENODEV from the acquired CPU sample was classified by the host observer');
  assert.match(showUnit(unit,env),/^ActiveState=inactive$/m);
  await waitFor('the CPU fixture accounting slice to unload',()=>holderReleased(run.holder,env));
});

for(const cleanupRefuses of [false,true])test(
  `a wedged launch client is joined before the setup failure arrives${cleanupRefuses?' with a cleanup refusal':''}`,async t=>{
  const root=testScratch(t,'wedged-launcher'),bin=join(root,'bin');
  mkdirSync(bin);
  writeFileSync(join(bin,'systemd-run'),`#!${process.execPath}
process.stdin.resume();
process.stdout.write('launcher ready');
`,{mode:0o755});
  if(cleanupRefuses)writeFileSync(join(bin,'systemctl'),`#!${process.execPath}
import {testEnvironment} from ${JSON.stringify(new URL('./test-environment.ts',import.meta.url).href)};
import {testUserManager} from ${JSON.stringify(new URL('./test-unit.ts',import.meta.url).href)};
const args=process.argv.slice(3);
if(args.includes('stop')&&args.at(-1).startsWith('ntsfixturecpu')){
  process.stderr.write('fixture accounting cleanup refused');
  process.exitCode=9;
}else{
  const result=testUserManager('systemctl',args,{env:testEnvironment({PATH:'/usr/bin:/bin'})});
  process.stdout.write(result.stdout);
  process.stderr.write(result.stderr);
  process.exitCode=result.status??1;
}
`,{mode:0o755});
  const env=fixtureEnvironment(t,{PATH:bin+':/usr/bin:/bin'}),unit=`nts-test-unit-wedged-${randomUUID()}.service`;
  let ready=false,ticks=0;
  const run=startTestUnit([`--unit=${unit}`,'--wait','--pipe','/usr/bin/true'],{env,stdin:'pipe'},
    ()=>ready?++ticks*TEST_HANG_MS:0);
  if(cleanupRefuses)t.after(()=>testUserManager('systemctl',['stop',run.holder],{env:fixtureEnvironment(t)}));
  run.child.stdout.on('data',line=>{if(line==='launcher ready')ready=true;});
  await assert.rejects(run.ended,error=>new RegExp(`fixture unit ${unit}: launcher did not enter its cgroup`).test(String(error))&&
    (!cleanupRefuses||String(error).includes(`releasing ${run.holder}: Error: fixture accounting cleanup refused`)));
  assert.ok(ready);
  assert.equal(run.child.signalCode,'SIGKILL');
  assert.ok(run.child.stdout.destroyed&&run.child.stderr.destroyed);
  if(!cleanupRefuses)await waitFor('the wedged launcher accounting slice to unload',()=>holderReleased(run.holder,env));
});

for(const property of ['CPUUsageNSec','InvocationID'])test(`the guard requires terminal ${property} before returning success`,async t=>{
  const root=testScratch(t,'unit-withheld-accounting'),bin=join(root,'bin');
  mkdirSync(bin);
  const unit=`nts-test-unit-withheld-${randomUUID()}.service`;
  writeFileSync(join(bin,'systemctl'),`#!${process.execPath}
import {testEnvironment} from ${JSON.stringify(new URL('./test-environment.ts',import.meta.url).href)};
import {testUserManager} from ${JSON.stringify(new URL('./test-unit.ts',import.meta.url).href)};
const args=process.argv.slice(3);
const result=testUserManager('systemctl',args,{env:testEnvironment({PATH:'/usr/bin:/bin'})});
const out=args.includes('show')&&args.includes(${JSON.stringify(unit)})&&/^ActiveState=inactive$/m.test(result.stdout)
  ?result.stdout.split(String.fromCharCode(10)).filter(line=>!line.startsWith(${JSON.stringify(property+'=')})).join(String.fromCharCode(10))
  :result.stdout;
process.stdout.write(out);
process.stderr.write(result.stderr);
process.exitCode=result.status??1;
`,{mode:0o755});
  const env=fixtureEnvironment(t,{PATH:bin+':/usr/bin:/bin'});
  const run=startTestUnit([`--unit=${unit}`,'--collect','--wait','--pipe','--quiet','/usr/bin/true'],{env});
  await assert.rejects(run.ended,error=>String(error).includes(unit)&&/owned invocation changed|terminal CPUUsageNSec is unavailable/.test(String(error)));
  await waitFor('the accounting slice to unload after the missing observation',()=>holderReleased(run.holder,env));
});
