import assert from 'node:assert/strict';
import {readFileSync,rmSync} from 'node:fs';
import {spawn} from 'node:child_process';
import {createRequire} from 'node:module';
import {test, type TestContext} from 'node:test';
import {createContext,runInContext} from 'node:vm';
import {SourceFacts} from './source-facts.ts';
import {testEnvironment} from './test-environment.ts';
import {newTestScratch} from './test-scratch.ts';
import {ownMemory} from './test-memory.ts';
import {declareOwnMembers} from './test-cgroup-members.ts';
import {gib,readLedger,reserve,SYSTEM_FLOOR_BYTES,type Decision,type Reservation} from './memory-ledger.ts';
import {fixedReservation} from './reservation.ts';
import {waitFor} from './test-wait.ts';
import {createTokenPool} from './token-pool.ts';
import {tokenClient} from './tokens.mjs';
import {CaseMemoryBroker} from './case-memory-broker.ts';
import {STEPS} from './step-table.mjs';
import {caseHistoryFile,caseMemoryKey,elasticHeldBytes,historyFile,LEAST_RESERVATION_BYTES,machineShare,peakReservation,readCostHistory,RESERVATION_PER_PEAK,unitReservation,unmeasuredLimit,writeCaseHistory,writeCostHistory} from './step-scheduling.ts';
import {ProgressBound,stepBoundWait} from './step-bound.ts';
import {reportMemoryFailure,sampleCgroup,CgroupDeparted,HostObservationError,hostObservations} from './host-observations.ts';

const GiB=2**30;
const MiB=2**20;
const {API}=createRequire(import.meta.url)('typescript/sync') as typeof import('typescript/sync');

// Execute the production policy with supplied observations and a controlled
// reservation transport. No subprocess, elapsed time or host memory decides it.
function policy(name='adjustMemory'){
  const source=readFileSync(new URL('./run.mjs',import.meta.url),'utf8'),api=new API();
  const lease=api.createSourceFile('run.mjs',source);
  try{
    const facts=new SourceFacts('tooling/gate/run.mjs',source,lease.sourceFile);
    const node=facts.ofKind(facts.ast.SyntaxKind.FunctionDeclaration).find(node=>facts.ast.isFunctionDeclaration(node)&&node.name?.text===name);
    if(node)return facts.code(node);
    const value=facts.ofKind(facts.ast.SyntaxKind.VariableDeclaration).find(node=>facts.ast.isVariableDeclaration(node)&&facts.ast.isIdentifier(node.name)&&node.name.text===name);
    if(value&&facts.ast.isVariableDeclaration(value)&&value.initializer)return facts.code(value.initializer);
    const assignment=facts.ofKind(facts.ast.SyntaxKind.BinaryExpression).find(node=>facts.ast.isBinaryExpression(node)
      &&node.operatorToken.kind===facts.ast.SyntaxKind.EqualsToken&&facts.code(node.left)===name);
    if(assignment&&facts.ast.isBinaryExpression(assignment))return facts.code(assignment.right);
    const field=facts.ofKind(facts.ast.SyntaxKind.PropertyAssignment).find(node=>facts.ast.isPropertyAssignment(node)&&facts.ast.isIdentifier(node.name)&&node.name.text===name);
    assert.ok(field&&facts.ast.isPropertyAssignment(field));return facts.code(field.initializer);
  }finally{lease.dispose();api.close();}
}

function controlledGrowth({grantAtCancellation=false,allocated:initial=10*GiB,deferAll=false,backfill=false}={}){
  let allocated=initial,drained=0,active=0,maximumActive=0,reschedules=0;
  const calls:number[]=[],kinds:boolean[]=[],cancelled:number[]=[],reports:string[]=[];
  const closed=Promise.withResolvers<void>();
  const pending:{bytes:number;draining:boolean;answer:ReturnType<typeof Promise.withResolvers<void>>;done:boolean}[]=[];
  void closed.promise.catch(()=>{});
  const state={
    stopping:false,summaryWritten:false,yielding:false,outrankedNow:false,drainReturn:null as Promise<void>|null,withholdBytes:0,memoryWanted:21*GiB,phaseReturnBytes:0,
    capacity:32*GiB,BLOCK:GiB,running:new Map<string,{draining:boolean;want:number}>(),auditPending:new Set<string>(),growth:null as null|{bytes:number;draining:boolean;controller:AbortController;withdrawn:boolean},
    memoryRecord:{shrinks:0,growths:0,withdrawn:0,waited_s:0},
    used:()=>({bytes:0}),outranked:():boolean=>state.yielding,reserved:()=>allocated,growthCeiling:():number=>state.capacity,
    tokenDemand:(u:{bytes:number})=>u.bytes,
    gib:(bytes:number)=>String(bytes),AbortController,Date:{now:()=>0},reportMemoryFailure,
    process:{stderr:{write:(message:string)=>reports.push(message)}},
    stop:(message:string):void=>{state.stopping=true;closed.reject(Error(message));},noteSize:()=>{},schedule:():void=>{},
    setImmediate:(callback:()=>void):NodeJS.Immediate=>{reschedules++;return setImmediate(callback);},
    reservation:{
      get drained(){return drained;},
      shrink:async(bytes:number)=>{allocated-=bytes;drained=Math.max(0,drained-bytes);},
      grow:(bytes:number,{signal,draining}:{signal:AbortSignal;draining:boolean}):Promise<void>=>{
        if(calls.length>=8)return Promise.reject(Error('controlled ledger operation loop'));
        assert.equal(active,0,'the old request settles before replacement');active++;maximumActive=Math.max(maximumActive,active);calls.push(bytes);kinds.push(draining);
        const answer=Promise.withResolvers<void>();
        if(calls.length===1||deferAll){
          const flight={bytes,draining,answer,done:false};pending.push(flight);
          signal.addEventListener('abort',()=>{
            if(flight.done)return;flight.done=true;
            cancelled.push(bytes);active--;
            if(grantAtCancellation){allocated+=bytes;if(draining&&(backfill||state.yielding))drained+=bytes;answer.resolve();}
            else answer.reject(Error('controlled cancellation'));
          },{once:true});
        }else{allocated+=bytes;if(draining&&(backfill||state.yielding))drained+=bytes;active--;answer.resolve();}
        return answer.promise;
      },
    },
  };
  const context=createContext(state);
  context.waitingPhases=runInContext('('+policy('waitingPhases')+')',context);
  const adjust=runInContext('('+policy()+')',context) as ()=>void;
  state.schedule=()=>{if(state.stopping)return;adjust();if(!state.growth)closed.resolve();};
  return {state,adjust,closed:closed.promise,calls,kinds,cancelled,reports,
    allocated:()=>allocated,maximumActive:()=>maximumActive,reschedules:()=>reschedules,
    rejectFirst(error:Error){const first=pending.find(flight=>!flight.done);assert.ok(first);first.done=true;active--;first.answer.reject(error);},
    grantFirst(){const first=pending.find(flight=>!flight.done);assert.ok(first);first.done=true;allocated+=first.bytes;if(first.draining&&(backfill||state.yielding))drained+=first.bytes;active--;first.answer.resolve();}};
}

test('an excessive ticket settles before its replacement can request the current gap',async()=>{
  const run=controlledGrowth();run.adjust();
  assert.deepEqual(run.calls,[11*GiB]);
  run.state.memoryWanted=11*GiB;run.adjust();
  assert.deepEqual(run.calls,[11*GiB],'abort starts synchronously but replacement awaits finally');
  assert.equal(run.state.growth?.withdrawn,true);
  await run.closed;
  assert.deepEqual(run.calls,[11*GiB,GiB]);assert.deepEqual(run.cancelled,[11*GiB]);
  assert.equal(run.allocated(),11*GiB);assert.equal(run.maximumActive(),1);assert.equal(run.state.growth,null);
  assert.equal(run.state.memoryRecord.withdrawn,1);assert.deepEqual(run.reports,[]);
});

test('a step whose tree listing is out keeps the run\'s memory until it is back',()=>{
  // Nothing runs or waits for memory: without the listing, all but the
  // slack is returned. A step that may yet pass and start what needs it
  // keeps the run's memory, and so its admission place, until it is back.
  const run=controlledGrowth();run.state.memoryWanted=0;
  run.state.auditPending.add('format');run.adjust();
  assert.equal(run.allocated(),10*GiB);assert.equal(run.state.memoryRecord.shrinks,0);assert.deepEqual(run.calls,[]);
  run.state.auditPending.delete('format');run.adjust();
  assert.ok(run.allocated()<10*GiB,String(run.allocated()));assert.equal(run.state.memoryRecord.shrinks,1);
});

test('a grant racing cancellation is retained once and excess memory is returned',async()=>{
  const run=controlledGrowth({grantAtCancellation:true});run.adjust();run.state.memoryWanted=11*GiB;run.adjust();
  await run.closed;
  assert.deepEqual(run.calls,[11*GiB]);assert.deepEqual(run.cancelled,[11*GiB]);
  assert.equal(run.allocated(),11*GiB);assert.equal(run.state.growth,null);
  assert.equal(run.state.memoryRecord.growths,1);assert.equal(run.state.memoryRecord.shrinks,1);assert.deepEqual(run.reports,[]);
});

test('a smaller useful ticket completes as a partial grant without cancellation',async()=>{
  const run=controlledGrowth();run.state.memoryWanted=11*GiB;run.adjust();
  run.state.memoryWanted=12*GiB;run.adjust();
  assert.deepEqual(run.calls,[GiB]);assert.deepEqual(run.cancelled,[]);
  assert.equal(run.state.growth?.withdrawn,false);run.grantFirst();await run.closed;
  assert.deepEqual(run.calls,[GiB,GiB]);assert.equal(run.allocated(),12*GiB);
  assert.equal(run.state.memoryRecord.withdrawn,0);assert.equal(run.maximumActive(),1);assert.deepEqual(run.reports,[]);
});

test('pending step demand greater than slack settles without giving its growth back',async()=>{
  const run=controlledGrowth({allocated:15*GiB});
  run.state.memoryWanted=0;run.state.used=()=>({bytes:15_951_986_688});
  run.state.running.set('tooling',{draining:false,want:4*GiB});
  run.adjust();assert.deepEqual(run.calls,[4*GiB]);run.grantFirst();await run.closed;
  assert.equal(run.allocated(),19*GiB);assert.equal(run.state.memoryRecord.shrinks,0);
  assert.equal(run.reschedules(),1,'a completed growth re-evaluates on the next macrotask');
  for(let i=0;i<12;i++)run.adjust();
  assert.deepEqual(run.calls,[4*GiB]);assert.equal(run.maximumActive(),1);
  assert.equal(run.state.growth,null);assert.deepEqual(run.reports,[]);
});

test('yielding grows only the started cohort and retains its unmet drain demand',async()=>{
  const run=controlledGrowth({allocated:4*GiB});
  run.state.yielding=true;run.state.used=()=>({bytes:4*GiB});
  run.state.memoryWanted=28*GiB;run.state.withholdBytes=8*GiB;
  run.state.running.set('started',{draining:false,want:2*GiB});
  run.adjust();assert.deepEqual(run.calls,[2*GiB]);assert.deepEqual(run.kinds,[true]);
  run.grantFirst();await run.closed;
  assert.equal(run.allocated(),6*GiB);
  for(let i=0;i<12;i++)run.adjust();
  assert.deepEqual(run.calls,[2*GiB]);assert.equal(run.state.memoryRecord.shrinks,0);
  assert.equal(run.reschedules(),1);assert.deepEqual(run.reports,[]);
});

test('yielding joins a mixed ticket before replacing it with a drain-only growth',async()=>{
  const run=controlledGrowth();run.adjust();
  assert.deepEqual(run.calls,[11*GiB]);assert.deepEqual(run.kinds,[false]);
  run.state.yielding=true;run.state.used=()=>({bytes:10*GiB});
  run.state.running.set('started',{draining:false,want:GiB});
  run.adjust();assert.deepEqual(run.calls,[11*GiB]);
  await run.closed;
  assert.deepEqual(run.calls,[11*GiB,GiB]);assert.deepEqual(run.kinds,[false,true]);
  assert.deepEqual(run.cancelled,[11*GiB]);assert.equal(run.maximumActive(),1);
  assert.equal(run.allocated(),11*GiB);assert.deepEqual(run.reports,[]);
});

test('yielding forbids a new step while keeping the started cohort eligible for case leases',()=>{
  const running=new Map([['started',{draining:false}]]),calls:string[]=[];
  const row={name:'new',fe:false};
  const state={preparing:false,stopping:false,summaryWritten:false,drainReturn:null,reservation:{drained:0},outranked:()=>true,outrankedNow:true,
    pending:['new'],running,BY_NAME:new Map([['new',row],['started',{name:'started',fe:false}]]),
    withhold:0,withholdBytes:0,memoryWanted:0,blockedBy:()=>null,preflight:()=>null,
    // No step here has a temporary of its own (run.mjs's disk admissions).
    diskAdmissions:new Map(),endDiskWait:()=>{},
    used:()=>({bytes:0,slots:0,fe:0,locks:new Set()}),admit:()=>({slots:1,rider:false}),
    start:(step:{name:string})=>{calls.push(step.name);},grant:()=>{},adjustMemory:()=>{},done:()=>{},lookAgain:()=>{},
    SLOTS:24,FRONTENDS:4,reserved:()=>GiB,tokenBytes:()=>GiB,wantMemory:()=>calls.push('memory'),
    rejectUnfittableCases:()=>{},rejectBlockedControllers:()=>false,growthCeiling:()=>32*GiB,tokenSlots:()=>24,tokenAdmission:()=>({ceiling:32*GiB}),
  };
  const context=createContext(state),schedule=runInContext('('+policy('schedule')+')',context) as ()=>void;
  context.tokenFreeBytes=runInContext('('+policy('tokenFreeBytes')+')',context);
  schedule();assert.deepEqual(calls,[]);assert.deepEqual(state.pending,['new']);
  const eligible=runInContext('('+policy('eligible')+')',context) as (step:string,bytes?:number)=>boolean;
  assert.equal(eligible('new'),false);assert.equal(eligible('started'),true);
  running.get('started')!.draining=true;assert.equal(eligible('started'),false);
  state.outranked=()=>false;schedule();assert.deepEqual(calls,['new']);
});

async function equalRankDrain(){
  const run=controlledGrowth({allocated:4*GiB,backfill:true});
  run.state.memoryWanted=0;run.state.used=()=>({bytes:4*GiB});
  run.state.running.set('started',{draining:false,want:2*GiB});
  run.adjust();run.grantFirst();await run.closed;
  assert.deepEqual(run.kinds,[true]);assert.equal(run.state.reservation.drained,2*GiB);
  let usedBytes=4*GiB;
  const starts:string[]=[],row={name:'pending',slots:1,min:1,fe:false,elastic:false};
  const state={...run.state,preparing:false,pending:['pending'],withhold:0,
    get drainReturn(){return run.state.drainReturn;},set drainReturn(value:Promise<void>|null){run.state.drainReturn=value;},
    BY_NAME:new Map([['pending',row]]),SLOTS:24,FRONTENDS:4,ELASTIC_CAP:6,tokenAddr:null,
    used:()=>({bytes:usedBytes,slots:1,fe:0,locks:new Set(),elastic:0,riding:0}),
    admit:(_step:typeof row,_u:unknown):{slots:number;short?:number;bytes?:number;rider?:boolean}=>({slots:0}),
    reservedForStarts:()=>0,stepBytes:()=>2*GiB,tiny:()=>false,
    blockedBy:()=>null,preflight:()=>null,fixedReservation:()=>0,
    diskAdmissions:new Map(),endDiskWait:()=>{},
    start:(step:typeof row):void=>{starts.push(step.name);state.running.set(step.name,{draining:false,want:0});},
    grant:()=>{},adjustMemory:()=>{},done:()=>{},lookAgain:()=>{},rejectUnfittableCases:()=>{},rejectBlockedControllers:()=>false,
    fittingWidth:(_step:typeof row,slots:number)=>slots,width:()=>1,
  };
  const context=createContext(state);
  state.admit=runInContext('('+policy('admit')+')',context) as typeof state.admit;
  state.reservedForStarts=runInContext('('+policy('reservedForStarts')+')',context) as typeof state.reservedForStarts;
  const schedule=runInContext('('+policy('schedule')+')',context) as ()=>void;
  return {run,state,starts,schedule,clearCohort(){state.running.clear();usedBytes=0;}};
}

test('an equal-rank drain grant cannot fund a new pending step before its running want consumes it',async()=>{
  const {run,state,starts,schedule}=await equalRankDrain();
  assert.equal(state.outranked(),false,'equal-rank work has no higher-priority yield');
  schedule();assert.deepEqual(starts,[]);assert.deepEqual(state.pending,['pending']);
  assert.equal(state.memoryWanted,8*GiB,'new work must ask for ordinary capacity beyond the protected grant');
  assert.equal(run.allocated(),6*GiB);assert.equal(state.reservedForStarts(),4*GiB);
});

test('an unresolved cohort return owns repeated scheduling until its rewrite and the next turn complete',async()=>{
  const {run,state,starts,schedule,clearCohort}=await equalRankDrain(),resumed=Promise.withResolvers<void>();
  const writing=Promise.withResolvers<void>(),persisted=Promise.withResolvers<void>();
  const shrink=run.state.reservation.shrink;let returns=0;
  run.state.reservation.shrink=(bytes:number)=>{
    returns++;const changed=shrink(bytes);writing.resolve();return changed.then(()=>persisted.promise);
  };
  clearCohort();state.adjustMemory=run.adjust;
  run.state.schedule=()=>{schedule();resumed.resolve();};
  schedule();assert.deepEqual(starts,[],'return completion cannot launch a new cohort synchronously');
  assert.ok(state.drainReturn);await writing.promise;
  assert.equal(run.state.reservation.drained,0);assert.equal(run.allocated(),4*GiB);
  schedule();run.adjust();
  assert.equal(returns,1,'all competing schedule and adjustment calls join the existing return');
  assert.deepEqual(starts,[],'a local zero marker does not prove the locked rewrite settled');
  persisted.resolve();
  await resumed.promise;
  assert.deepEqual(starts,['pending']);assert.equal(run.reschedules(),2);
  assert.equal(state.drainReturn,null);
  assert.deepEqual(run.reports,[]);
});

test('token demand comes only from live started steps and excludes pending-step withhold when draining',()=>{
  const state={tokenAddr:'owned',SLOTS:24,FRONTENDS:4,withhold:20,withholdBytes:8*GiB,
    running:new Map([['started',{draining:false}],['closing',{draining:true}]]),
    tok:{waiting:[{step:'new',bytes:12*GiB},{step:'closing',bytes:10*GiB},{step:'started',bytes:2*GiB}],offers(){return this.waiting.values();}},
    BY_NAME:new Map(['new','closing','started'].map(name=>[name,{name,fe:false}])),tokenBytes:()=>GiB,
    capacity:32*GiB,growthCeiling:()=>32*GiB,outrankedNow:false};
  const context=createContext(state);
  for(const name of ['tokenSlots','tokenAdmission','caseFootprint','waitingPhases'])context[name]=runInContext('('+policy(name)+')',context);
  const used={bytes:4*GiB,slots:4,riding:0,fe:0};
  const demand=runInContext('('+policy('tokenDemand')+')',context) as (u:typeof used,withheld?:number,slots?:number)=>number;
  assert.equal(demand(used),4*GiB,'the pending fixed step withholds all free slots');
  assert.equal(demand(used,0,0),6*GiB,'only the running step case is completion demand');
  state.growthCeiling=()=>8*GiB;
  state.tok.waiting.unshift({step:'started',bytes:5*GiB});
  assert.equal(demand(used,0,0),6*GiB,'a case that cannot fit beside this cohort leaves the smaller demand visible');
});

for(const barrier of [false,true])test(`a census waiting at the enforcing ceiling${barrier?' behind an exhausted bypass barrier':''} spends no execution allowance`,async t=>{
  const step={name:'test262-census-c',fe:false}, independent='tests';
  const owned={want:0,draining:false}, fixed={want:0,draining:false};
  const running=new Map([[step.name,owned],[independent,fixed]]);
  const cpu={usageUsec:0,waitingUsec:0}, boundClock=new ProgressBound({execution_s:3},0);
  const heavy=1.75*GiB, light=128*MiB, ending=new AbortController();
  let requests=0;
  const pool=createTokenPool({width:2,now:()=>0,claim:()=>1,
    free:():number=>context.tokenSlots(used().slots),eligible:(name,bytes):boolean=>context.eligible(name,bytes),
    observe:event=>{if(event.event==='token.request')requests++;}});
  const used=()=>({bytes:128*MiB+(running.has(independent)?18*GiB:0)+(pool.sized.get(step.name)?.bytes??0),
    slots:Number(running.has(independent))+pool.total,riding:0,fe:0});
  const pending:Promise<unknown>[]=[],leases:(()=>void)[]=[];
  t.after(async()=>{
    ending.abort();await Promise.allSettled(pending);
    for(const release of leases)release();
    pool.close();await pool.closed;
  });
  const context=createContext({
    step,owned,elastic:true,scope:{group:'/fixture/census'},boundClock,boundState:boundClock.observe(0,undefined,cpu),stepBoundWait,
    startupDirectory:undefined,startupByLease:new Map(),
    running,used,capacity:29*GiB,observedGrowthCapacity:19.75*GiB,BLOCK:GiB,
    SLOTS:2,FRONTENDS:2,withhold:0,withholdBytes:0,outrankedNow:false,outranked:()=>false,
    reservation:{bytes:20*GiB,drained:0,grow:()=>assert.fail('the ceiling prevents further growth'),
      shrink:()=>assert.fail('a quarter GiB excess does not return a block')},
    BY_NAME:new Map([[step.name,step]]),tokenAddr:'owned',tok:pool,
    tokenBytes:()=>GiB,tokensOf:()=>pool.held.get(step.name)??0,diskWaitsNow:()=>[],wantMemory:()=>{},
    stopping:false,summaryWritten:false,drainReturn:null,growth:null,phaseReturnBytes:0,memoryWanted:0,auditPending:new Set(),
  });
  for(const name of ['reserved','growthCeiling','tokenSlots','tokenAdmission','tokenFreeBytes','caseFootprint','tokenDemand',
    'eligible','waitingPhases','adjustMemory'])context[name]=runInContext('('+policy(name)+')',context);
  const observe=runInContext('('+policy('owned.observeBound')+')',context) as (now:number,u:ReturnType<typeof used>,sample:typeof cpu)=>void;
  const address=await pool.start();assert.ok(address);
  const client=tokenClient(address,step.name);
  const ask=(project:string,bytes:number)=>{
    const promise=client.acquire({project},ending.signal,bytes).then(release=>{if(release)leases.push(release);return release;});
    pending.push(promise);void promise.catch(()=>{});return promise;
  };
  const guard={timeoutMs:10_000};
  assert.equal(context.eligible(step.name,heavy),false);
  const head=ask('head.test.ts',heavy);
  await waitFor('the census head to queue',()=>pool.waiting.length===1,guard);
  let tail;
  if(barrier){
    for(let index=0;index<2;index++){
      const bypass=ask(`bypass-${index}.test.ts`,light);
      await waitFor('the small case to bypass the head',()=>pool.total===1,guard);
      const release=await bypass;assert.ok(release);release();await release.closed;
    }
    tail=ask('tail.test.ts',light);
    await waitFor('the third small case to reach the pool',()=>requests===4,guard);
    assert.deepEqual(pool.waiting.map(request=>request.bytes),[heavy,light]);
  }
  assert.equal(pool.total,0);
  assert.deepEqual(Array.from(pool.offers(),request=>request.bytes),[heavy]);
  assert.equal(context.tokenFreeBytes(used().bytes),1664*MiB);
  context.adjustMemory();
  observe(0,used(),cpu);
  observe(4500,used(),cpu);
  const {used_s,waited_s,expired}=context.boundState;
  assert.deepEqual({used_s,waited_s,expired},{used_s:0,waited_s:{memory:4.5},expired:undefined});
  running.delete(independent);
  pool.grant();
  assert.equal(pool.total,barrier?2:1,'the independent grant return admits every remaining lease');
  assert.deepEqual(Array.from(pool.active,request=>request.bytes),barrier?[heavy,light]:[heavy]);
  assert.ok(await head);
  if(tail)assert.ok(await tail);
});

// Run the production scheduling functions against an enforcing ledger with
// owned observations. Synthetic children only supply lifecycle transitions;
// the runner and ledger decide every width, ticket, withdrawal and verdict.
async function ownedGrowth(t:TestContext,{
  holder=false,caseLease,standing=0,controllers=['tooling'],
  totalGiB=31,availableGiB=holder?20:17,runnerGiB=4,initialGiB=caseLease===undefined?20:18,
  forecast=(slots:number)=>slots*2.5*GiB,withClippy=false,observeRoom=false,
}:{holder?:boolean;caseLease?:number;standing?:number;controllers?:string[];
  totalGiB?:number;availableGiB?:number;runnerGiB?:number;initialGiB?:number;forecast?:(slots:number)=>number;withClippy?:boolean;observeRoom?:boolean}={}){
  const root=newTestScratch('unfittable-gate-growth');
  const available=(gibibytes:number)=>ownMemory(root,{totalKiB:totalGiB*2**20,availableKiB:Math.round(gibibytes*2**20)});
  const env=available(totalGiB);
  declareOwnMembers(env,[process.pid]);
  const host=hostObservations(env);
  const ending=new AbortController(), reports:string[]=[];
  let firstWait:Decision|undefined,completed=false,failure:string|undefined;
  let reservation:Reservation|undefined,blocker:Reservation|undefined;
  t.after(async()=>{
    ending.abort();reservation?.release();blocker?.release();
    await Promise.all([reservation?.closed,blocker?.closed]);
    rmSync(root,{recursive:true,force:true});
  });
  const options={env,everyMs:10,signal:ending.signal,report:(line:string)=>reports.push(line),
    used:(entry:{what:string})=>(entry.what==='holder'?5:runnerGiB)*GiB};
  const row={name:'tests',slots:8,min:4,fe:false,elastic:false};
  const clippy=STEPS.find(step=>step.name==='clippy')!;
  const fixed=withClippy?[row,clippy]:[row];
  const byName=new Map([...fixed,...controllers.map(name=>({name,slots:8,min:1,fe:false,elastic:true}))].map(step=>[step.name,step]));
  const starts:{name:string;slots:number}[]=[],failures:string[]=[],cases:number[]=[];
  const tok={waiting:caseLease===undefined?[]:controllers.map(step=>({step,bytes:caseLease,memory:{identity:{path:'large.test.ts'}}})),
    offers(){return this.waiting.values();}};
  const running=new Map(controllers.map(name=>[name,{elastic:true,draining:false,slots:0,want:0,extra:caseLease===undefined?4*GiB:standing,charge:standing}]));
  const context=createContext({
    BY_NAME:byName,
    SLOTS:24,FRONTENDS:24,ELASTIC_CAP:6,FAIL_FAST:false,
    tokenAddr:'owned',tok,gib,host,capacity:host.memory().totalBytes-SYSTEM_FLOOR_BYTES,observedGrowthCapacity:undefined,growthCapacityAt:-Infinity,BLOCK:GiB,
    stopping:false,preparing:false,summaryWritten:false,outrankedNow:false,drainReturn:null,growth:null,
    pending:caseLease===undefined?fixed.map(step=>step.name):[],running,auditPending:new Set(),diskAdmissions:new Map(),
    withhold:0,withholdBytes:0,memoryWanted:0,phaseReturnBytes:0,memoryCheck:null,
    memoryRecord:{shrinks:0,growths:0,withdrawn:0,waited_s:0},
    blockedBy:()=>null,preflight:()=>null,tiny:()=>false,width:(name:string)=>byName.get(name)?.slots??8,fixedReservation,
    rustTests:[],testForecast:(_step:typeof row,slots:number)=>({bytes:forecast(slots)}),tokenBytes:()=>GiB,
    sizingPhase:(step:typeof row)=>{assert.equal(step.name,'clippy');return {bytes:3_164_602_368};},
    used:()=>({bytes:[...running.values()].reduce((sum,r)=>sum+r.extra,0),slots:[...running.values()].reduce((sum,r)=>sum+r.slots,0),
      elastic:running.size,riding:0,fe:0,locks:new Set()}),
    tokensOf:()=>0,sampleStep:()=>{},peakReservation,
    account:()=>{},feedSteps:()=>{},publishToCome:()=>{},applyBound:()=>{},
    outranked:()=>false,noteSize:()=>{},lookAgain:()=>{},report:()=>{},setImmediate,Date,AbortController,reportMemoryFailure,
    process:{stderr:{write:(line:string)=>reports.push(line)}},
    done:()=>{context.summaryWritten=true;completed=true;},
    stop:(reason:string)=>{context.stopping=true;failure=reason;},
    start:(step:typeof row,slots:number)=>{
      starts.push({name:step.name,slots});
      running.set(step.name,{elastic:false,draining:false,slots,want:0,extra:context.stepBytes(step,slots),charge:0});
      setImmediate(()=>{running.clear();schedule();});
    },
    finish:(_name:string,_verdict:string,reason:string)=>failures.push(reason),
    grant:()=>{
      const w=tok.waiting[0];
      if(w&&running.has(w.step)&&eligible(w.step,w.bytes)){
        cases.push(w.bytes);tok.waiting.shift();
        setImmediate(()=>{running.delete(w.step);schedule();});
      }
    },
  });
  for(const name of ['growthCeiling','observeGrowth','reserved','reservedForStarts','memoryRefusal','fittingWidth','stepBytes','admit',
    'tokenSlots','tokenAdmission','tokenFreeBytes','caseFootprint','tokenDemand','adjustMemory','schedule','wantMemory',
    'standingGrant','returnIdleGrants','returnIdleMargin','rejectUnfittableCases','rejectBlockedControllers','failAdmission',
    'waitingPhases','eligible','watchMemory']){
    context[name]=runInContext('('+policy(name)+')',context);
  }
  const schedule=context.schedule as ()=>void;
  const eligible=context.eligible as (step:string,bytes:number)=>boolean;
  for(const [name,controller] of running)Object.assign(controller,{scope:{kill:()=>{
    failures.push(String((controller as {admissionFailure?:string}).admissionFailure));
    setImmediate(()=>{
      running.delete(name);tok.waiting=tok.waiting.filter(w=>w.step!==name);schedule();
    });
  }}});
  reservation=await reserve({what:'gate runner',bytes:initialGiB*GiB,priority:'culprit-search'},{
    ...options,observe:decision=>{
      if(decision.grows&&!decision.admitted)firstWait??=decision;
      context.observeGrowth(decision);
    },
  });
  context.reservation=reservation;
  if(holder)blocker=await reserve({what:'holder',bytes:6*GiB,priority:'culprit-search'},options);
  available(availableGiB);
  if(observeRoom)context.observedGrowthCapacity=reservation.growthCapacity!();
  schedule();
  const guard={timeoutMs:10_000,stopped:()=>failure};
  return {starts,failures,cases,context,env,available,
    async wait(){await waitFor('the owned growth ticket to wait',()=>firstWait!==undefined,guard);assert.ok(firstWait);return firstWait;},
    async completed(){
      try{await waitFor('the owned gate runner to finish',()=>completed,guard);}
      catch(error){throw Error(`owned runner still holds ${reservation?.bytes} bytes for ${[...running.keys()]}\n${reports.slice(-10).join('\n')}`,{cause:error});}
    },
    async endHolder(){blocker?.release();await blocker?.closed;available(25);}};
}

test('#1252: a 20 + 4 GiB growth on a 31 GiB machine narrows the Rust tests and completes',async t=>{
  const run=await ownedGrowth(t);
  const decision=await run.wait();
  assert.equal(decision.fits,false);
  assert.equal(decision.capacityBytes,19*GiB);
  await run.completed();
  assert.deepEqual(run.starts,[{name:'tests',slots:6}]);
  assert.deepEqual(run.failures,[]);
  assert.equal(run.context.memoryRecord.withdrawn,1);
  assert.deepEqual(readLedger(run.env.NTS_MEMORY_LEDGER).waiting,[]);
});

test('#1252: a 24 GiB Rust tests forecast on a 31 GiB machine narrows to live room',async t=>{
  const run=await ownedGrowth(t,{controllers:[],forecast:slots=>slots*3*GiB});
  assert.equal((await run.wait()).capacityBytes,19*GiB);
  await run.completed();
  assert.deepEqual(run.starts,[{name:'tests',slots:6}]);
  assert.deepEqual(run.failures,[]);
  assert.equal(run.context.memoryRecord.withdrawn,1);
  assert.deepEqual(readLedger(run.env.NTS_MEMORY_LEDGER).waiting,[]);
});

for(const withClippy of [false,true])test(`Rust tests wait at 8.7 GiB${withClippy?' while clippy starts':''} and run after unledgered memory raises room to 9.5 GiB`,async t=>{
  const narrowest=9*GiB-2*MiB;
  const run=await ownedGrowth(t,{controllers:[],initialGiB:1,runnerGiB:0,availableGiB:10.7,withClippy,
    forecast:slots=>narrowest+(slots-1)*GiB});
  const decision=await run.wait();
  assert.equal(decision.fits,false);
  assert.equal(gib(decision.capacityBytes),'8.7 GiB');
  const beforeRelease=withClippy?[{name:'clippy',slots:6}]:[];
  // The measured clippy forecast rounds the run's grant from 1 to 3 GiB.
  const exactGrowth=narrowest-(withClippy?3:1)*GiB;
  const getExactTicket=()=>readLedger(run.env.NTS_MEMORY_LEDGER).waiting.find(entry=>entry.bytes===exactGrowth);
  if(withClippy)await waitFor('clippy to start before the release',()=>run.starts.length>0,{timeoutMs:10_000});
  try{
    await waitFor('the exact narrowest growth to wait',()=>getExactTicket()!==undefined,{timeoutMs:10_000});
  }catch(error){
    const waiting=readLedger(run.env.NTS_MEMORY_LEDGER).waiting.map(entry=>entry.bytes);
    throw Error(`held ${run.context.reservation.bytes}; waiting for growths ${waiting.join(', ')}; starts ${JSON.stringify(run.starts)}`,{cause:error});
  }
  assert.deepEqual(run.starts,beforeRelease);
  assert.deepEqual(run.failures,[]);
  assert.equal(run.context.memoryRecord.growths,withClippy?1:0);
  assert.equal(getExactTicket()?.fits,false);
  run.available(11.5);
  await run.completed();
  assert.deepEqual(run.starts,[...beforeRelease,{name:'tests',slots:1}]);
  assert.deepEqual(run.failures,[]);
  assert.equal(run.context.memoryRecord.withdrawn,1,'only the oversized ticket is withdrawn');
  assert.deepEqual(readLedger(run.env.NTS_MEMORY_LEDGER).waiting,[]);
});

test('Rust tests retain their minimum from a 15 GiB grant while waiting at 8.7 GiB',async t=>{
  const narrowest=9*GiB-2*MiB;
  const run=await ownedGrowth(t,{controllers:[],initialGiB:15,runnerGiB:0,availableGiB:10.7,observeRoom:true,
    forecast:slots=>narrowest+(slots-1)*GiB});
  assert.equal(gib(run.context.observedGrowthCapacity),'8.7 GiB');
  assert.deepEqual(run.starts,[]);
  assert.equal(run.context.reservation.bytes,9*GiB,'shrink returns excess and keeps the width-one grant');
  const ledger=()=>readLedger(run.env.NTS_MEMORY_LEDGER);
  await waitFor('the retained 9 GiB grant to reach the ledger',()=>ledger().admitted[0]?.bytes===9*GiB,{timeoutMs:10_000});
  assert.deepEqual(ledger().waiting,[]);
  run.available(11.5);
  run.context.watchMemory();
  await run.completed();
  assert.deepEqual(run.starts,[{name:'tests',slots:1}]);
  assert.deepEqual(run.failures,[]);
  assert.equal(run.context.memoryRecord.growths,0,'the retained grant covers the start');
});

test('Rust tests above capacity minus the system floor are refused by name before asking to grow',async t=>{
  const run=await ownedGrowth(t,{controllers:[],initialGiB:1,runnerGiB:0,availableGiB:10.7,forecast:()=>30*GiB});
  await run.completed();
  assert.deepEqual(run.starts,[]);
  assert.deepEqual(run.failures,[
    `memory: tests needs ${gib(30*GiB)} (${30*GiB} bytes) at its narrowest; only ${gib(29*GiB)} (${29*GiB} bytes) can ever fit above the system floor`,
  ]);
  assert.deepEqual(readLedger(run.env.NTS_MEMORY_LEDGER).waiting,[]);
  assert.equal(run.context.memoryRecord.growths,0);
  assert.equal(run.context.memoryRecord.withdrawn,0);
});

test('a growth that fits after an admitted holder ends waits and starts at its original width',async t=>{
  const run=await ownedGrowth(t,{holder:true});
  const decision=await run.wait();
  assert.equal(decision.fits,true);
  assert.equal(decision.capacityBytes,27*GiB);
  assert.deepEqual(run.starts,[]);
  assert.equal(readLedger(run.env.NTS_MEMORY_LEDGER).waiting.find(entry=>entry.id===decision.id)?.bytes,4*GiB);
  await run.endHolder();
  await run.completed();
  assert.deepEqual(run.starts,[{name:'tests',slots:8}]);
  assert.deepEqual(run.failures,[]);
  assert.equal(run.context.memoryRecord.withdrawn,0);
});

test('a single case above the ceiling fails its step by name with both sizes',async t=>{
  const run=await ownedGrowth(t,{caseLease:22*GiB,totalGiB:21});
  await run.completed();
  assert.deepEqual(run.starts,[]);
  assert.deepEqual(run.failures,[
    `memory: tooling case large.test.ts needs ${gib(22*GiB)} (${22*GiB} bytes) at its narrowest; only ${gib(19*GiB)} (${19*GiB} bytes) can ever fit above the system floor`,
  ]);
  assert.deepEqual(readLedger(run.env.NTS_MEMORY_LEDGER).waiting,[]);
});

test('a 19 GiB case with a 128 MiB controller fails by its total footprint',async t=>{
  const run=await ownedGrowth(t,{caseLease:19*GiB,standing:128*MiB,totalGiB:21});
  await run.completed();
  assert.deepEqual(run.cases,[]);
  assert.deepEqual(run.failures,[
    `memory: tooling case large.test.ts needs ${gib(19*GiB+128*MiB)} (${19*GiB+128*MiB} bytes) at its narrowest (19.0 GiB lease, 128.0 MiB standing grant); only ${gib(19*GiB)} (${19*GiB} bytes) can ever fit above the system floor`,
  ]);
});

test('a case starts when its lease and controller together equal the ceiling',async t=>{
  const run=await ownedGrowth(t,{caseLease:19*GiB-128*MiB,standing:128*MiB});
  await run.completed();
  assert.deepEqual(run.cases,[19*GiB-128*MiB]);
  assert.deepEqual(run.failures,[]);
  assert.deepEqual(readLedger(run.env.NTS_MEMORY_LEDGER).waiting,[]);
});

test('two idle controllers above the ceiling release one footprint and run the surviving lease',async t=>{
  const lease=19*GiB-128*MiB;
  const run=await ownedGrowth(t,{caseLease:lease,standing:128*MiB,controllers:['tooling','program-oracles'],totalGiB:21});
  await run.completed();
  assert.deepEqual(run.cases,[lease]);
  assert.equal(run.failures.length,1);
  assert.match(run.failures[0]!,/tooling case large\.test\.ts with 2 idle controllers.*256\.0 MiB standing grant/);
  assert.deepEqual(readLedger(run.env.NTS_MEMORY_LEDGER).waiting,[]);
});

for(const spent of [false,true])test(`combined controller admission ${spent?'excludes an exhausted bypass tail':'keeps an available bypass'}`,async t=>{
  const normal=new AbortController(),toolingStop=new AbortController();
  const names=['tooling','program-oracles'];
  const rows=new Map(names.map(name=>[name,{name,fe:false}]));
  const failures:string[]=[];
  const running=new Map(names.map(name=>[name,{
    elastic:true,draining:false,extra:128*MiB,charge:128*MiB,want:0,scope:{kill:()=>{failures.push(name);toolingStop.abort();}},
  }]));
  let requests=0;
  const pool=createTokenPool({
    width:2,now:()=>0,claim:()=>1,free:()=>2-pool.total,
    eligible:(step,bytes):boolean=>context.eligible(step,bytes),
    observe:event=>{if(event.event==='token.request')requests++;},
  });
  const pending:Promise<unknown>[]=[],leases:(()=>void)[]=[];
  t.after(async()=>{
    toolingStop.abort();normal.abort();
    await Promise.allSettled(pending);
    for(const release of leases)release();
    pool.close();await pool.closed;
  });
  const used=()=>({
    bytes:[...running.keys()].reduce((sum,name)=>sum+128*MiB+(pool.sized.get(name)?.bytes??0),0),
    slots:pool.total,riding:0,fe:0,
  });
  const context=createContext({
    running,used,BY_NAME:rows,tok:pool,capacity:19*GiB,growthCeiling:()=>19*GiB,reserved:()=>19*GiB,
    SLOTS:2,FRONTENDS:2,outranked:()=>false,outrankedNow:false,withhold:0,withholdBytes:0,tokenAddr:'owned',
    tokenBytes:()=>128*MiB,tokensOf:(name:string)=>pool.held.get(name)??0,sampleStep:()=>{},peakReservation,
    stopping:false,gib,process:{stderr:{write:()=>{}}},wantMemory:()=>{},
  });
  for(const name of ['tokenSlots','tokenAdmission','tokenFreeBytes','caseFootprint','tokenDemand','eligible','memoryRefusal',
    'failAdmission','standingGrant','returnIdleGrants','returnIdleMargin','waitingPhases','rejectBlockedControllers'])context[name]=runInContext('('+policy(name)+')',context);
  const address=await pool.start();assert.ok(address);
  const ask=(step:string,project:string,bytes:number,signal:AbortSignal)=>{
    const promise=tokenClient(address,step).acquire({project},signal,bytes).then(release=>{if(release)leases.push(release);return release;});
    pending.push(promise);void promise.catch(()=>{});return promise;
  };
  const heavy=19*GiB-128*MiB;
  const head=ask('tooling','head.test.ts',heavy,toolingStop.signal);
  await waitFor('the tooling head to queue first',()=>pool.waiting.length===1,{timeoutMs:10_000});
  const survivor=ask('program-oracles','survivor',heavy,normal.signal);
  await waitFor('both controller heads to wait',()=>pool.waiting.length===2,{timeoutMs:10_000});
  const bypasses=spent?2:1;
  for(let index=0;index<bypasses;index++){
    const light=ask('tooling',`small-${index}.test.ts`,128*MiB,toolingStop.signal);
    await waitFor('the light lease to bypass the head',()=>pool.total===1,{timeoutMs:10_000});
    const release=await light;assert.ok(release);release();await release.closed;
  }
  const tail=ask('tooling','tail.test.ts',128*MiB,toolingStop.signal);
  await waitFor('the tail to reach the token pool',()=>requests===3+bypasses,{timeoutMs:10_000});
  if(spent){
    assert.equal(pool.total,0);
    assert.equal(pool.waiting.length,3,'the small tail remains queued');
    assert.deepEqual(Array.from(pool.offers(),request=>request.bytes),[heavy,heavy]);
    assert.equal(context.tokenDemand(used()),256*MiB,'the queue has no offer that could use more memory');
    context.rejectBlockedControllers();
    assert.deepEqual(failures,['tooling']);
    await Promise.all([head,tail]);
    running.delete('tooling');pool.grant();
    await waitFor('the remaining controller lease',()=>pool.total===1,{timeoutMs:10_000});
    assert.ok(await survivor);
  }else{
    assert.equal(pool.total,1);
    assert.ok(await tail);
    context.rejectBlockedControllers();
    assert.deepEqual(failures,[]);
  }
});

for(const shortfall of [1,2])test(`a 1 GiB lease ${shortfall===1?'waits behind':'can precede'} a landing short by ${shortfall} GiB`,async t=>{
  const root=newTestScratch('yielding-gate-case'),ending=new AbortController();
  const env=ownMemory(root,{availableKiB:12*2**20,totalKiB:31*2**20});
  declareOwnMembers(env,[process.pid]);
  const held:Reservation[]=[];
  t.after(async()=>{
    ending.abort();
    for(const reservation of held)reservation.release();
    await Promise.all(held.map(reservation=>reservation.closed));
    rmSync(root,{recursive:true,force:true});
  });
  const options={env,signal:ending.signal,used:()=>0,everyMs:10,report:()=>{}};
  const blocker=await reserve({bytes:8*GiB,what:'other landing job',priority:'landing'},options);
  held.push(blocker);
  const reservation=await reserve({bytes:2*GiB,what:'gate runner',priority:'full-check'},options);
  held.push(reservation);
  const order:string[]=[];
  const landing=reserve({bytes:(2+shortfall)*GiB,what:'waiting landing',priority:'landing'},options)
    .then(owner=>{held.push(owner);order.push('landing');});
  void landing.catch(()=>{});
  await waitFor('the landing ticket in the owned ledger',()=>reservation.outranked(),{timeoutMs:10_000});
  const wait=reservation.higherPriorityWait?.();
  assert.equal(wait?.shortfallBytes,shortfall*GiB);
  assert.equal(wait?.waitsForCharge,false);
  let occupied=0;
  const row={name:'tooling',fe:false},used=()=>({bytes:occupied*GiB,slots:occupied,fe:0});
  const context=createContext({
    reservation,used,growthCeiling:()=>29*GiB,reserved:()=>reservation.bytes,outranked:()=>reservation.outranked(),
    outrankedNow:true,withhold:0,withholdBytes:0,SLOTS:24,FRONTENDS:24,tokenAddr:'owned',
    running:new Map([[row.name,{draining:false}]]),BY_NAME:new Map([[row.name,row]]),
    tok:{waiting:[{step:row.name,bytes:GiB}],offers(){return this.waiting.values();}},tokenBytes:()=>GiB,wantMemory:()=>assert.fail('covered case asked to grow'),
  });
  for(const name of ['tokenSlots','tokenAdmission','tokenFreeBytes','caseFootprint','tokenDemand','eligible'])context[name]=runInContext('('+policy(name)+')',context);
  const offer=()=>{if(context.eligible(row.name,GiB))order.push('case');};
  const before=shortfall>1;
  assert.equal(context.tokenDemand(used()),before?GiB:0);
  offer();
  assert.deepEqual(order,before?['case']:[]);
  occupied=1;
  assert.equal(context.tokenSlots(occupied),0,'while one lease runs, a higher rank sees every return');
  assert.equal(context.eligible(row.name,GiB),false);
  occupied=0;
  blocker.release();
  await blocker.closed;
  await landing;
  context.outrankedNow=reservation.outranked();
  offer();
  assert.deepEqual(order,before?['case','landing','case']:['landing','case']);
});

for(const mode of ['slack','cohort','exact','select'] as const)test({
  slack:'a landing waiting on unused promise gets the returned grant first',
  cohort:'a landing waiting on live charge gets the finite started cohort',
  exact:'a charge-dependent completion lease grows by exactly its 128 MiB gap',
  select:'a yielding runner backfills 128 MiB beside a larger attainable 640 MiB lease',
}[mode],async t=>{
  const needsCharge=mode!=='slack',exact=mode==='exact'||mode==='select',multiple=mode==='select';
  const root=newTestScratch('landing-waits-for-runner'),ending=new AbortController();
  const available=(mibibytes:number)=>ownMemory(root,{availableKiB:mibibytes*1024,totalKiB:31*2**20});
  const initialRoom=exact?2560:6144,controllerCharge=(exact?192:512)*MiB,initialGrant=(exact?192:640)*MiB;
  const env=available(initialRoom);
  declareOwnMembers(env,[process.pid]);
  const held:Reservation[]=[];
  t.after(async()=>{
    ending.abort();
    for(const reservation of held)reservation.release();
    await Promise.all(held.map(reservation=>reservation.closed));
    rmSync(root,{recursive:true,force:true});
  });
  const options={env,signal:ending.signal,used:(entry:{what:string})=>entry.what==='gate runner'?512*MiB:0,everyMs:10,report:()=>{}};
  const reservation=await reserve({bytes:initialGrant,what:'gate runner',priority:'full-check'},options);
  held.push(reservation);
  const gaps:number[]=[];
  const grow=reservation.grow.bind(reservation);
  reservation.grow=(bytes,options)=>{gaps.push(bytes);return grow(bytes,options);};
  const events:string[]=[];
  const landing=reserve({bytes:(exact?768:needsCharge?4352:4096)*MiB,what:'waiting landing',priority:'landing'},options)
    .then(owner=>{held.push(owner);events.push('landing');});
  void landing.catch(()=>{});
  await waitFor('the landing to queue behind the lower runner',()=>reservation.outranked(),{timeoutMs:10_000});
  const wait=reservation.higherPriorityWait?.();
  assert.equal(wait?.shortfallBytes,0);
  assert.equal(wait?.waitsForCharge,needsCharge);

  const controller={elastic:true,draining:false,extra:initialGrant,charge:controllerCharge,want:0};
  const running=new Map([['tooling',controller]]);
  const waiting=[{step:'tooling',bytes:128*MiB}];
  const row={name:'tooling',fe:false},successor={name:'successor',fe:false};
  const other={name:'program-oracles',fe:false};
  if(multiple){
    running.set(other.name,{...controller,extra:0,charge:0});
    waiting.unshift({step:other.name,bytes:640*MiB});
  }
  let occupied=0;
  const used=()=>({bytes:(running.get(row.name)?.extra??0)+occupied*128*MiB,slots:occupied,fe:0});
  const context=createContext({
    reservation,running,used,growthCeiling:()=>exact?GiB:29*GiB,reserved:()=>reservation.bytes,peakReservation,
    outrankedNow:false,outrankedRead:0,yieldingCohort:null,outrankedSince:0,Date,
    withhold:0,withholdBytes:0,memoryWanted:0,SLOTS:24,FRONTENDS:24,tokenAddr:'owned',
    stopping:false,preparing:false,summaryWritten:false,drainReturn:null,observedGrowthCapacity:undefined,
    BY_NAME:new Map([row,other,successor].map(step=>[step.name,step])),pending:[successor.name],
    tok:{waiting,offers:()=>waiting.values()},tokenBytes:()=>128*MiB,memoryRecord:{outranked:0,outranked_s:0,shrinks:0,growths:0,withdrawn:0,waited_s:0},
    account:()=>{},sampleStep:()=>{},tokensOf:()=>occupied,feedSteps:()=>{},publishToCome:()=>{},applyBound:()=>{},
    rejectUnfittableCases:()=>{},rejectBlockedControllers:()=>false,advancePhases:()=>{},adjustMemory:()=>{},lookAgain:()=>{},
    auditPending:new Set(),phaseReturnBytes:0,growth:null,BLOCK:GiB,noteSize:()=>{},setImmediate,AbortController,reportMemoryFailure,
    blockedBy:()=>null,preflight:()=>null,diskAdmissions:new Map(),admit:()=>({slots:1}),
    start:(step:{name:string})=>events.push(step.name),stop:assert.fail,
    process:{stdout:{write:()=>{}},stderr:{write:()=>{}}},wantMemory:()=>{},
    grant:()=>{
      const index=waiting.findIndex(request=>context.eligible(request.step,request.bytes));
      if(index>=0){
        occupied++;waiting.splice(index,1);events.push('case');
      }
    },
  });
  for(const name of ['outranked','tokenSlots','tokenAdmission','tokenFreeBytes','caseFootprint','tokenDemand','eligible','schedule',
    'standingGrant','returnIdleMargin','waitingPhases','watchMemory'])context[name]=runInContext('('+policy(name)+')',context);
  if(exact)context.adjustMemory=runInContext('('+policy('adjustMemory')+')',context);
  context.schedule();
  assert.deepEqual(Array.from(context.yieldingCohort),multiple?['tooling',other.name]:['tooling']);
  assert.deepEqual(context.pending,['successor']);
  assert.deepEqual(events,[]);
  assert.equal(context.tokenDemand(used()),initialGrant+(needsCharge?128*MiB:0));
  if(exact){
    assert.deepEqual(gaps,[128*MiB]);
    await waitFor('the exact draining lease to start',()=>events.length>0,{timeoutMs:10_000});
    assert.equal(reservation.drained,128*MiB);
  }
  if(multiple){
    assert.deepEqual(waiting,[{step:other.name,bytes:640*MiB}]);
    assert.deepEqual(events,['case']);
    return;
  }
  if(!exact)context.watchMemory();
  assert.equal(controller.extra,controllerCharge);

  if(needsCharge){
    // The remaining two leases arrive serially from the same started step.
    // Each release is visible to the higher rank before the next is offered.
    const remaining=2;
    for(let index=0;index<remaining;index++){
      context.schedule();
      assert.equal(occupied,1);
      assert.equal(context.tokenSlots(occupied),0);
      assert.equal(readLedger(env.NTS_MEMORY_LEDGER).waiting.some(entry=>entry.id===wait?.id),true);
      occupied=0;
      if(index+1<remaining)waiting.push({step:'tooling',bytes:128*MiB});
    }
    running.delete('tooling');
    // Model retirement for this policy fixture. A live runner whose own
    // charge still blocks the head after the cohort has gone is #1261.
    available(initialRoom+512);
    reservation.release();
    await reservation.closed;
    await landing;
    assert.deepEqual(events,['case','case','landing']);
    assert.equal(events.filter(event=>event==='case').length,remaining);
  }else{
    assert.deepEqual(events,[]);
    await reservation.shrink(128*MiB);
    await landing;
    assert.deepEqual(events,['landing']);
    assert.equal(reservation.active(),true,'the live controller did not have to exit');
  }
  assert.deepEqual(context.pending,['successor']);
});

for(const yielding of [false,true])test(`sampling and child close run while a following ${yielding?'draining ':''}growth remains pending`,async()=>{
  const run=controlledGrowth({deferAll:true}),following=Promise.withResolvers<void>();
  if(yielding){
    run.state.yielding=true;run.state.used=()=>({bytes:10*GiB});
    run.state.running.set('started',{draining:false,want:11*GiB});
  }
  const schedule=run.state.schedule;
  run.state.schedule=()=>{schedule();following.resolve();};
  run.adjust();run.state.memoryWanted=22*GiB;
  if(yielding)run.state.running.get('started')!.want=12*GiB;
  run.grantFirst();await following.promise;
  assert.deepEqual(run.calls,[11*GiB,GiB]);assert.ok(run.state.growth);
  const sampled=Promise.withResolvers<void>();
  const sampler=setInterval(()=>sampled.resolve(),1);
  const child=spawn(process.execPath,['--version'],{env:testEnvironment(),stdio:'ignore'});
  const reaped=new Promise<void>((resolve,reject)=>{
    child.once('error',reject);
    child.once('close',(code,signal)=>{
      try{assert.equal(code,0);assert.equal(signal,null);assert.ok(run.state.growth);resolve();}catch(error){reject(error);}
    });
  });
  try{await Promise.all([sampled.promise,reaped]);assert.ok(run.state.growth);}
  finally{clearInterval(sampler);run.grantFirst();await run.closed;}
  assert.equal(run.reschedules(),2);assert.equal(run.maximumActive(),1);
  assert.equal(run.allocated(),22*GiB);assert.deepEqual(run.reports,[]);
  assert.deepEqual(run.kinds,[yielding,yielding]);
});

test('yielding sampling returns only idle elastic history and keeps live case grants',()=>{
 const idle={draining:false,elastic:true,extra:3*GiB,want:GiB,charge:128*2**20};
 const active={draining:false,elastic:true,extra:3*GiB,want:0,charge:128*2**20};
 const fixed={draining:false,elastic:false,extra:3*GiB,want:0,charge:128*2**20};
 let adjustments=0,samples=0,published=0;const bounds:string[]=[];
 const state={stopping:false,summaryWritten:false,reservation:{active:()=>true},account:()=>{},outranked:()=>true,outrankedNow:true,
  running:new Map([['idle',idle],['active',active],['fixed',fixed]]),sampleStep:()=>{samples++;},
  tokensOf:(name:string)=>name==='active'?1:0,peakReservation,limitOf:()=>4*GiB,nearGrant:()=>GiB/16,growthOf:()=>GiB,MIB:2**20,
  feedSteps:()=>{},publishToCome:()=>{published++;},applyBound:(name:string)=>bounds.push(name),
  adjustMemory:()=>{adjustments++;},schedule:()=>{adjustments++;},observedGrowthCapacity:undefined,stop:()=>assert.fail('active reservation rejected'),
 };
 const context=createContext(state);
 for(const name of ['standingGrant','returnIdleMargin'])context[name]=runInContext('('+policy(name)+')',context);
 const sample=runInContext('('+policy('watchMemory')+')',context) as ()=>void;
 sample();assert.equal(idle.extra,peakReservation([128*2**20]));assert.equal(idle.want,0);
 assert.equal(published,1,'each sample publishes the run\'s growth still to come when it has moved');
 assert.equal(active.extra,3*GiB);assert.equal(fixed.extra,3*GiB);assert.equal(adjustments,1);assert.equal(samples,3);
 assert.deepEqual(bounds,['idle','active','fixed']);
 idle.charge=0;sample();assert.equal(idle.extra,peakReservation([1]));
 state.outrankedNow=false;idle.extra=3*GiB;sample();assert.equal(idle.extra,3*GiB,'ordinary sampling retains the existing grant policy');
});

test('the run publishes a rise in its growth still to come at once, a fall only past a few blocks and once a second, and keeps its last figure when a write is skipped',async()=>{
 const writes:{bytes:number;forBytes:number}[]=[];let written=true,figure=GiB,now=0;
 const state:Record<string,unknown>={stopping:false,summaryWritten:false,toComeWriting:false,toComePublished:GiB,toComeAt:0,TO_COME_STEP:64*2**20,
  reservation:{toCome:async(bytes:number,forBytes:number)=>{writes.push({bytes,forBytes});return written;}},
  stepsToCome:()=>figure,reserved:()=>10*GiB,host:{now:()=>now},process:{stderr:{write:()=>{}}}};
 const publish=runInContext('('+policy('publishToCome')+')',createContext(state)) as ()=>void;
 const settle=()=>new Promise(resolve=>setImmediate(resolve));
 figure=GiB+32*2**20;publish();await settle();
 assert.deepEqual(writes,[],'a change below the step is not written');
 figure=2*GiB;publish();await settle();
 assert.deepEqual(writes,[{bytes:2*GiB,forBytes:10*GiB}],'a rise is written at once, against the bytes it was computed from');
 assert.equal(state.toComePublished,2*GiB);
 now=500;figure=GiB;publish();await settle();
 assert.equal(writes.length,1,'a fall within a second of the last write waits');
 now=1500;publish();await settle();
 assert.deepEqual(writes.at(-1),{bytes:GiB,forBytes:10*GiB},'a fall past a few blocks, a second on');
 written=false;figure=3*GiB;publish();await settle();
 assert.equal(state.toComePublished,GiB,'a skipped write leaves the last published figure, so the next sample tries again');
 publish();await settle();
 assert.equal(writes.length,4,'and it does');
});

test('a rejected growth retains the observation stack before the runner stops',async()=>{
  const run=controlledGrowth(),error=Error('supplied memory read EIO');
  const stopped=assert.rejects(run.closed,/memory: supplied memory read EIO/);
  run.adjust();run.rejectFirst(error);await stopped;
  assert.equal(run.state.stopping,true);assert.deepEqual(run.reports,[error.stack+'\n']);
});

const countStep = STEPS.find(step => step.name === 'native-counts')!;
const countRows = Array.from({length: 8}, (_, index) => 'benchmarks/cases/count-' + index);
const eightRowPeak = 5_718_533_216; // Full-check count seed at eight tokens.
for (const {label, peak, width, rowPeak} of [
  {label: 'uses the measured eight-row peak for an eight-row bound', peak: eightRowPeak, width: 8},
  {label: 'uses a single-row sample as a token forecast at width eight', peak: 400 * MiB, width: 1},
  {label: 'prefers a row forecast to the step forecast', peak: eightRowPeak, width: 8, rowPeak: 256 * MiB},
  {label: 'keeps the cold-case floor for a new step', peak: 0, width: 8},
]) test('native-counts ' + label, async t => {
  const root = newTestScratch('count-token-memory');
  t.after(() => rmSync(root, {recursive: true, force: true}));
  const env = ownMemory(root, {availableKiB: 32 * MiB, totalKiB: 32 * MiB, clock: {kind: 'fixed', now: 0}});
  const unitPeak = Math.ceil(peak / width);
  if (peak) assert.equal(writeCostHistory(historyFile(env), {
    steps: [{name: countStep.name, memory: {unit: 'token', peak: unitPeak}}],
  }), undefined);
  if (rowPeak) assert.equal(writeCaseHistory(caseHistoryFile(countStep.name, env, root), [{
    key: caseMemoryKey({step: countStep.name, backend: countStep.name, path: countRows[0]!}), peak: rowPeak,
  }]), undefined);
  const host = hostObservations(env);
  const caseMemory = new CaseMemoryBroker({root, env, host, report: assert.fail,
    boundary: () => assert.fail('this fixture runs no worker commands')});
  const BY_NAME = new Map([[countStep.name, countStep]]);
  const install = Promise.withResolvers<void>();
  const limits = {max: 0};
  let wantedMax = 0;
  const step = {elastic: true, slots: countRows.length, draining: false, extra: 0,
    scope: {limits, async limit({max}: {max: number}) {
      wantedMax = Math.max(wantedMax, max);
      await install.promise;
      limits.max = wantedMax;
    }},
  };
  const capacity = host.memory().totalBytes - SYSTEM_FLOOR_BYTES;
  const context = createContext({BY_NAME, caseMemory, capacity, SLOTS: 24, BLOCK: GiB, PAGE: 4096,
    MEMORY: new Map(), HISTORY: readCostHistory(historyFile(env)), width: () => countRows.length,
    machineShare, unitReservation, unmeasuredLimit, elasticHeldBytes, RESERVATION_PER_PEAK,
    running: new Map([[countStep.name, step]]), gib, process: {stderr: {write: assert.fail}},
  });
  for (const name of ['shareOf', 'pages', 'withMargin', 'runawayBound', 'tokensOf', 'heldBytes', 'tokenBytes'])
    context[name] = runInContext('(' + policy(name) + ')', context);
  for (const name of ['sizing', 'limitOf']) runInContext(policy(name), context);
  const prepare = runInContext('(' + policy('prepare') + ')', context);
  const answering = runInContext('(' + policy('answering') + ')', context);
  const runawayBound = context.runawayBound as (grant: number) => number;
  const tokenFloor: number = context.tokenBytes(countStep);
  const initialBound = runawayBound(tokenFloor);
  limits.max = wantedMax = initialBound;
  const grants = new Map<string, number>();
  const pool = createTokenPool({width: countRows.length, now: host.now, claim: () => 1,
    free: () => countRows.length - pool.total, prepare, answering,
    observe: event => {
      if (event.event === 'token.grant' && event.context && event.bytes !== undefined)
        grants.set(event.context, event.bytes);
    },
  });
  context.tok = pool;
  const address = await pool.start();
  assert.ok(address);
  const client = tokenClient(address, countStep.name);
  const leases: (() => void)[] = [];
  const received = new Map<string, number>();
  const acquisitions = countRows.map(async project => {
    const release = await client.acquire({project, backend: countStep.name});
    assert.ok(release);
    leases.push(release);
    assert.ok(release.case);
    received.set(release.case.id, limits.max);
  });
  const acquired = Promise.all(acquisitions);
  void acquired.catch(() => {});
  try {
    await waitFor('the pool to grant all eight count tokens', () => pool.total === countRows.length, {timeoutMs: 10_000});
    assert.equal(pool.held.get(countStep.name), countRows.length);
    assert.equal(limits.max, initialBound);
    let grantedBytes = 0;
    const requiredBounds = new Map<string, number>();
    for (const request of pool.active) {
      assert.ok(request.lease && request.bytes !== undefined);
      grantedBytes += request.bytes;
      const required = runawayBound(Math.max(tokenFloor, grantedBytes));
      requiredBounds.set(request.lease, required);
      if (required <= initialBound) continue;
      // Check the server socket so delayed client I/O cannot hide an early reply.
      assert.equal(request.sock.bytesWritten, 0, 'the pool replied before the MemoryMax write finished');
      assert.equal(received.has(request.lease), false);
    }
    install.resolve();
    await acquired;
    for (const [lease, required] of requiredBounds) {
      const atReceipt = received.get(lease);
      assert.ok(atReceipt !== undefined && atReceipt >= required, 'the client received a lease before its bound was installed');
    }
    if (width === 8 && peak && !rowPeak)
      assert.ok(limits.max >= peak, `eight rows received ${gib(limits.max)} for a measured ${gib(peak)} peak`);
    const tokenForecast = peak ? peakReservation([unitPeak]) : LEAST_RESERVATION_BYTES;
    const first = rowPeak ? peakReservation([rowPeak]) : tokenForecast;
    const expected = [first, ...countRows.slice(1).map(() => tokenForecast)].sort((a, b) => a - b);
    assert.deepEqual([...grants.values()].sort((a, b) => a - b), expected);
    const expectedBound = runawayBound(Math.max(tokenFloor, expected.reduce((sum, bytes) => sum + bytes, 0)));
    assert.equal(limits.max, expectedBound);
    if (width === 1) assert.ok(limits.max > runawayBound(tokenForecast), 'the single-row grant sizes each token');
  } finally {
    install.resolve();
    pool.cancel();
    await Promise.allSettled(acquisitions);
    for (const release of leases) release();
    pool.close();
    await pool.closed;
  }
});

test('phase growth is acknowledged only after admission and verified kernel bounds', async () => {
  const opening = Promise.withResolvers<void>(), verify = Promise.withResolvers<void>();
  const cap = {max:2 * GiB};
  const scope = {
    limits:cap, get workerLimit(){return cap.max;},
    caseLimit:async (_bytes:number) => {},
    limit:async ({max}:{max:number}) => { opening.resolve(); await verify.promise; cap.max = max; },
    memoryEvents:() => ({own_oom:0, oom_kill:0}),
  };
  const ack = Promise.withResolvers<void>();
  const next = {name:'wide',bytes:3 * GiB,phaseSized:true,basis:'measured',growth:0,resolve:ack.resolve,reject:ack.reject};
  const phases:{current:{name:string;bytes:number};finished:unknown[];next?:typeof next;applying?:Promise<void>} =
    {current:{name:'small',bytes:GiB},finished:[],next};
  const running = {phase:phases,scope,charge:0,extra:0,want:0,grown:0};
  let reserved = 2 * GiB;
  const grant = () => phases.current.bytes + running.extra;
  const context = createContext({
    running:new Map([['step',running]]), sampleStep:()=>{}, grantOf:grant, runawayBound:(bytes:number)=>2 * bytes,
    nearGrant:()=>0, used:()=>({bytes:grant()}), reserved:()=>reserved, stopping:false,
    phaseRecord:()=>({ended_at:'verified'}), phaseReturnBytes:0, process:{stderr:{write:()=>{}}},
    gib:String, caseCosts:null, stop:assert.fail, isCommandExit:()=>false, setImmediate:()=>{}, schedule:()=>{},capacity:32*GiB,
  });
  const advance = runInContext('('+policy('advancePhases')+')', context) as () => void;
  advance();
  assert.equal(next.growth, 2 * GiB);
  assert.equal(grant(), GiB);
  assert.equal(phases.applying, undefined);
  reserved = 3 * GiB;
  advance();
  await opening.promise;
  assert.equal(phases.current.name,'small');
  assert.equal(grant(),3 * GiB);
  assert.equal(scope.workerLimit,2 * GiB);
  verify.resolve();
  await ack.promise;
  assert.equal(phases.current.name,'wide');
  assert.equal(grant(),3 * GiB);
  assert.equal(scope.workerLimit,6 * GiB);
  await phases.applying;
});

const coverageReplays=[
  {arm:'phase first'},
  {arm:'case fits first',caseFirst:true},
  {arm:'live shortage',wait:true,chargeMiB:256,hardCapacity:29*GiB},
  {arm:'hard shortage',hardShortage:true,chargeMiB:256},
  {arm:'case waits first',caseFirst:true,wait:true,chargeMiB:256,hardCapacity:29*GiB},
  {arm:'case-only wait',caseFirst:true,wait:true,chargeMiB:128,grantMiB:128,ceiling:19*GiB},
  {arm:'all eight slots held',hardShortage:true,phaseExtraMiB:64,fullWidth:true,runSlots:8,chargeMiB:128,grantMiB:128},
  {arm:'one slot free',caseFirst:true,fullWidth:true,runSlots:9,chargeMiB:128,grantMiB:128},
];
for(const {
  arm,caseFirst=false,wait=false,hardShortage=false,chargeMiB=96,grantMiB=256,
  phaseExtraMiB=caseFirst?64:0,fullWidth=false,runSlots=2,
  ceiling=19*GiB+128*MiB,hardCapacity=19*GiB+128*MiB,
} of coverageReplays)test(`#1264: a coverage handoff beside a 3 GiB lease, ${arm}`,async t=>{
  const standing=grantMiB*MiB, retained=128*MiB, leaseBytes=3*GiB;
  const initial=16*GiB+standing, phaseBytes=19*GiB+phaseExtraMiB*MiB;
  const total=hardCapacity+SYSTEM_FLOOR_BYTES;
  const root=newTestScratch('coverage-handoff');
  const available=(bytes:number)=>ownMemory(root,{totalKiB:total/1024,availableKiB:bytes/1024});
  const env=available(total);
  declareOwnMembers(env,[process.pid]);
  const host=hostObservations(env), ending=new AbortController(), caseEnding=new AbortController();
  const events:string[]=[], reports:string[]=[];
  const verify=Promise.withResolvers<void>();
  const queued=Promise.withResolvers<void>();
  let requestSeen=false;
  const fixed=STEPS.find(step=>step.name==='rust-inputs')!;
  const elastic=STEPS.find(step=>step.name==='tooling')!;
  const cap={max:2*16*GiB};
  const worker={
    elastic:false, draining:false, slots:fullWidth?fixed.slots:1, extra:0, want:0, grown:0, charge:0,
    phase:{current:{name:fixed.memoryPhases![0],bytes:16*GiB},finished:[]},
    scope:{
      limits:cap, get workerLimit(){return cap.max;},
      caseLimit:async()=>{},
      limit:async({max}:{max:number})=>{events.push('coverage bound');await verify.promise;cap.max=max;},
      memoryEvents:()=>({own_oom:0,oom_kill:0}),
    },
  };
  const controller={
    elastic:true,draining:false,slots:1,extra:standing,want:0,charge:chargeMiB*MiB,
    scope:{kill:()=>{events.push('case refused');caseEnding.abort();}},
  };
  const running=new Map<string,typeof worker|typeof controller>([[fixed.name,worker],[elastic.name,controller]]);
  let reservation:Reservation|undefined, failure:string|undefined;
  let acquisition:ReturnType<ReturnType<typeof tokenClient>['acquire']>|undefined;
  const pool=createTokenPool({
    width:runSlots, now:host.now, claim:()=>1, free:():number=>context.tokenSlots(context.used().slots),
    beforeGrant:():void=>context.beforeGrant(),
    eligible:(step,bytes):boolean=>context.eligible(step,bytes),
    observe:event=>{
      if(event.event==='token.request'){requestSeen=true;queued.resolve();}
      if(event.event==='token.grant')events.push('case grant');
    },
  });
  t.after(async()=>{
    context.stopping=true;verify.resolve();ending.abort();caseEnding.abort();
    const [lease]=await Promise.allSettled([acquisition]);
    if(lease.status==='fulfilled')lease.value?.();
    pool.close();reservation?.release();
    await Promise.all([pool.closed,reservation?.closed]);
    rmSync(root,{recursive:true,force:true});
  });
  const context=createContext({
    BY_NAME:new Map([fixed,elastic].map(step=>[step.name,step])), running,
    SLOTS:runSlots, FRONTENDS:2, tok:pool, tokenAddr:'owned', host, capacity:host.memory().totalBytes-SYSTEM_FLOOR_BYTES,
    BLOCK:GiB, observedGrowthCapacity:undefined, growthCapacityAt:-Infinity, outrankedNow:false, outranked:()=>false, lookAgain:()=>{},
    pending:[], auditPending:new Set(), stopping:false, preparing:false, summaryWritten:false, drainReturn:null,
    withhold:0, withholdBytes:0, memoryWanted:0, memoryCheck:null, growth:null, phaseReturnBytes:0,
    memoryRecord:{shrinks:0,growths:0,withdrawn:0,waited_s:0},
    tokenBytes:()=>GiB, elasticHeldBytes, sampleStep:()=>{}, peakReservation, AbortController, Date,
    setImmediate:(run:()=>void)=>setImmediate(()=>{
      // The broker can reconsider its queue as soon as the ledger admits growth.
      if(run===context.schedule)pool.grant();
      run();
    }),
    sizingPhase:()=>({bytes:phaseBytes,phaseSized:true,basis:'measured'}), runawayBound:(bytes:number)=>2*bytes, nearGrant:()=>0,
    phaseRecord:()=>({ended_at:'verified'}), gib, noteSize:()=>{}, caseCosts:null, isCommandExit:()=>false,
    process:{stderr:{write:(line:string)=>reports.push(line)}}, reportMemoryFailure,
    stop:(reason:string)=>{context.stopping=true;failure=reason;},
    grant:()=>pool.grant(), done:()=>{context.summaryWritten=true;},
  });
  for(const name of ['used','tokensOf','heldBytes','grantOf','growthCeiling','observeGrowth','reserved','reservedForStarts',
    'tokenSlots','tokenAdmission','tokenFreeBytes','caseFootprint','tokenDemand','eligible','beforeGrant',
    'standingGrant','returnIdleGrants','returnIdleMargin','rejectUnfittableCases','rejectBlockedControllers','failAdmission',
    'memoryRefusal','advancePhases','waitingPhases','yieldIdleForHandoffs','requestPhase','schedule','adjustMemory','wantMemory']){
    context[name]=runInContext('('+policy(name)+')',context);
  }
  reservation=await reserve({what:'wide gate runner',bytes:initial,priority:'full-check'},{
    env,everyMs:10,signal:ending.signal,used:()=>4*GiB,report:line=>reports.push(line),observe:context.observeGrowth,
  });
  context.reservation=reservation;
  available(ceiling+SYSTEM_FLOOR_BYTES-4*GiB);
  context.observedGrowthCapacity=reservation.growthCapacity!();
  assert.equal(context.growthCeiling(),ceiling);
  const address=await pool.start();assert.ok(address);
  acquisition=tokenClient(address,elastic.name).acquire({project:'coverage-neighbour.test.ts'},caseEnding.signal,leaseBytes);
  void acquisition.catch(()=>{});
  const guard={timeoutMs:10_000,stopped:()=>failure};
  // Begin the handoff before the broker's deferred growth check can run.
  await Promise.race([queued.promise,waitFor('the 3 GiB lease to queue',()=>requestSeen,guard)]);
  assert.equal(pool.waiting.length,1);
  assert.equal(context.used().bytes+leaseBytes-ceiling,fullWidth?0:128*MiB);
  if(fullWidth){
    assert.equal(worker.slots,8);
    assert.equal(context.tokenSlots(context.used().slots),caseFirst?1:0);
  }
  if(wait){
    context.adjustMemory();
    assert.equal(context.growth,null,'a fixed step that is still running may return memory');
  }
  const ack:Promise<void>=context.requestPhase(fixed,worker,fixed.memoryPhases![1]);
  void ack.catch(()=>{});
  const ledger=()=>readLedger(env.NTS_MEMORY_LEDGER);
  if(hardShortage){
    assert.deepEqual(events,['case refused'],'an impossible mixed cohort refuses one controller');
    const needed=ceiling+(fullWidth?64:128)*MiB;
    const blocked=fullWidth?'rust-inputs phase coverage with tooling case':'tooling case with pending rust-inputs phase coverage';
    assert.ok(reports.some(line=>line.startsWith(
      `-- tooling: memory: ${blocked} needs ${gib(needed)} (${needed} bytes)`) &&
      line.includes(`only ${gib(ceiling)} (${ceiling} bytes) can ever fit`) &&
      (!fullWidth||line.includes('tooling case has no free execution slot'))),reports.join('\n'));
    assert.equal(controller.extra,standing,'the refused controller keeps its live grant until reaped');
    assert.equal(context.growth,null);
    assert.deepEqual(ledger().waiting,[]);
    assert.equal(await acquisition,null);
    running.delete(elastic.name);
    context.schedule();
  }else if(wait){
    assert.equal(context.growth?.bytes,leaseBytes,'ask for the exact gap of the smallest selectable work');
    await waitFor('the exact 3 GiB growth to wait',()=>ledger().waiting.some(row=>row.bytes===leaseBytes&&row.fits===false),guard);
    assert.equal(controller.extra,standing,'the controller still uses all of its forecast');
    assert.deepEqual(events,[]);
    available(ceiling+SYSTEM_FLOOR_BYTES-4*GiB+128*MiB);
  }else{
    const footprint=context.used().bytes;
    assert.ok(context.growth||events.length,
      `neither can start: coverage is ${gib(footprint+phaseBytes-16*GiB-ceiling)} short and the queued case is ${gib(footprint+leaseBytes-ceiling)} short`);
    if(fullWidth)assert.equal(context.growth?.bytes,leaseBytes,'the case can use the free slot');
    assert.equal(controller.extra,retained,'the idle controller returns the 128 MiB of unused forecast');
  }
  if(caseFirst){
    await waitFor('the fitting case to take its lease',()=>events.length>0,guard);
    assert.deepEqual(events,['case grant']);
  }else if(!hardShortage){
    await waitFor('coverage to take its full grant',()=>events.length>0,guard);
    pool.grant();
    assert.deepEqual(events,['coverage bound'],'the unacknowledged phase already owns the returned room');
    assert.equal(context.grantOf(fixed.name,worker),phaseBytes);
    assert.equal(controller.extra,wait?standing:retained);
    assert.equal(pool.waiting.length,1);
  }
  verify.resolve();
  if(caseFirst){
    const release=await acquisition;assert.ok(release);release();await release.closed;
    running.delete(elastic.name);
    context.schedule();
  }
  await waitFor('the coverage phase to reach its verified bound',()=>worker.phase.finished.length===1,guard);
  await ack;
  events.push('coverage acknowledged');
  running.delete(fixed.name);
  context.schedule();
  if(!caseFirst&&!hardShortage){
    const release=await acquisition;assert.ok(release);release();await release.closed;
    running.delete(elastic.name);
    context.schedule();
  }
  const coverage=['coverage bound','coverage acknowledged'];
  assert.deepEqual(events,hardShortage?['case refused',...coverage]:caseFirst?['case grant',...coverage]:[...coverage,'case grant']);
  assert.equal(context.summaryWritten,true);
  assert.deepEqual(ledger().waiting,[]);
});

test('the runner ends a departed scope sample while retaining its measured peak',()=>{
  const group='/owned/step';let failure:Error|undefined;
  const context=createContext({sampleCgroup,HostObservationError,isCommandExit:()=>false,host:{cgroupCharge:()=>{if(failure)throw failure;return 123;}}});
  runInContext(policy('chargeOf'),context);
  const sample=runInContext('('+policy('sampleStep')+')',context) as (step:{scope:{group:string};charge:number;peakCharge:number})=>void;
  const step={scope:{group},charge:0,peakCharge:0};sample(step);assert.equal(step.peakCharge,123);
  failure=new CgroupDeparted(group,Object.assign(Error('supplied departed read'),{code:'ENODEV'}));
  sample(step);assert.equal(step.charge,0);assert.equal(step.peakCharge,123);
  for(const error of [new CgroupDeparted('/other',Error('wrong group')),new HostObservationError('named EIO observation')]){
    failure=error;assert.throws(()=>sample(step),value=>value===error);
  }
});
