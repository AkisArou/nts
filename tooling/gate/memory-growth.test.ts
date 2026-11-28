import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {spawn} from 'node:child_process';
import {createRequire} from 'node:module';
import {test} from 'node:test';
import {createContext,runInContext} from 'node:vm';
import {SourceFacts} from './source-facts.ts';
import {testEnvironment} from './test-environment.ts';
import {peakReservation} from './step-scheduling.ts';
import {admissible,type Queued} from './memory-ledger.ts';
import {reportMemoryFailure,sampleCgroup,CgroupDeparted,HostObservationError} from './host-observations.ts';

const GiB=2**30;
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
    const field=facts.ofKind(facts.ast.SyntaxKind.PropertyAssignment).find(node=>facts.ast.isPropertyAssignment(node)&&facts.ast.isIdentifier(node.name)&&node.name.text===name);
    assert.ok(field&&facts.ast.isPropertyAssignment(field));return facts.code(field.initializer);
  }finally{lease.dispose();api.close();}
}

// The production adjustment and the functions it hands work to, in one
// context: assignments to the run's module state land on `state`.
function adjustment(state:object):()=>void{
  const context=createContext(state);
  for(const name of ['requestGrowth','adjustBetweenSteps'])runInContext(policy(name),context);
  return runInContext('('+policy()+')',context) as ()=>void;
}

// `retains`: a landing's or culprit search's run, which keeps its next step's
// demand between steps; false is an agent's or the full check's.
// `tryAdmits`: whether one decision at a fresh arrival admits a probe now.
function controlledGrowth({grantAtCancellation=false,allocated:initial=10*GiB,deferAll=false,backfill=false,retains=true,tryAdmits=false}={}){
  let allocated=initial,drained=0,active=0,maximumActive=0,reschedules=0,admits=tryAdmits;
  const calls:number[]=[],kinds:boolean[]=[],arrivals:boolean[]=[],cancelled:number[]=[],reports:string[]=[],tries:number[]=[],shrinks:number[]=[];
  const closed=Promise.withResolvers<void>();
  const pending:{bytes:number;draining:boolean;answer:ReturnType<typeof Promise.withResolvers<void>>;done:boolean}[]=[];
  void closed.promise.catch(()=>{});
  const state={
    stopping:false,summaryWritten:false,yielding:false,outrankedNow:false,drainReturn:null as Promise<void>|null,withholdBytes:0,memoryWanted:21*GiB,phaseReturnBytes:0,
    RETAINS_BETWEEN_STEPS:retains,betweenSteps:null as Promise<void>|null,arrival:false,
    capacity:32*GiB,BLOCK:GiB,running:new Map<string,{draining:boolean;want:number}>(),growth:null as null|{bytes:number;draining:boolean;controller:AbortController;withdrawn:boolean},
    memoryRecord:{shrinks:0,growths:0,withdrawn:0,waited_s:0},
    used:()=>({bytes:0}),outranked:():boolean=>state.yielding,reserved:()=>allocated,tokenShort:()=>0,
    tokenDemand:(u:{bytes:number})=>u.bytes,
    gib:(bytes:number)=>String(bytes),AbortController,Date:{now:()=>0},reportMemoryFailure,
    process:{stderr:{write:(message:string)=>reports.push(message)}},
    stop:(message:string):void=>{state.stopping=true;closed.reject(Error(message));},noteSize:()=>{},schedule:():void=>{},
    setImmediate:(callback:()=>void):NodeJS.Immediate=>{reschedules++;return setImmediate(callback);},
    reservation:{
      get drained(){return drained;},
      shrink:async(bytes:number)=>{shrinks.push(bytes);allocated-=bytes;drained=Math.max(0,drained-bytes);},
      tryGrow:async(bytes:number)=>{
        assert.equal(active,0,'a probe never runs beside a growth');tries.push(bytes);
        if(admits)allocated+=bytes;return admits;
      },
      grow:(bytes:number,{signal,draining,arrives}:{signal:AbortSignal;draining:boolean;arrives:boolean}):Promise<void>=>{
        if(calls.length>=8)return Promise.reject(Error('controlled ledger operation loop'));
        assert.equal(active,0,'the old request settles before replacement');active++;maximumActive=Math.max(maximumActive,active);calls.push(bytes);kinds.push(draining);arrivals.push(arrives);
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
  const adjust=adjustment(state);
  state.schedule=()=>{if(state.stopping)return;adjust();if(!state.growth&&!state.betweenSteps)closed.resolve();};
  return {state,adjust,closed:closed.promise,calls,kinds,arrivals,cancelled,reports,tries,shrinks,
    allocated:()=>allocated,maximumActive:()=>maximumActive,reschedules:()=>reschedules,
    probesAdmit(value:boolean){admits=value;},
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
    // No step here has a temporary of its own (run.mjs's disk claims).
    diskBlocked:()=>false,lookAgainForDisk:()=>{},diskClaims:new Map(),endDiskWait:()=>{},
    used:()=>({bytes:0,slots:0,fe:0,locks:new Set()}),admit:()=>({slots:1,rider:false}),
    start:(step:{name:string})=>{calls.push(step.name);},grant:()=>{},adjustMemory:()=>{},done:()=>{},lookAgain:()=>{},
    SLOTS:24,FRONTENDS:4,reserved:()=>GiB,tokenBytes:()=>GiB,wantMemory:()=>calls.push('memory'),
  };
  const context=createContext(state),schedule=runInContext('('+policy('schedule')+')',context) as ()=>void;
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
    diskBlocked:()=>false,lookAgainForDisk:()=>{},diskClaims:new Map(),endDiskWait:()=>{},
    start:(step:typeof row):void=>{starts.push(step.name);state.running.set(step.name,{draining:false,want:0});},
    grant:()=>{},adjustMemory:()=>{},done:()=>{},lookAgain:()=>{},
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
    tok:{waiting:[{step:'new',bytes:12*GiB},{step:'closing',bytes:10*GiB},{step:'started',bytes:2*GiB}]},
    BY_NAME:new Map(['new','closing','started'].map(name=>[name,{name,fe:false}])),tokenBytes:()=>GiB};
  const demand=runInContext('('+policy('tokenDemand')+')',createContext(state)) as (u:{bytes:number;slots:number;fe:number},withheld?:number,slots?:number)=>number;
  const used={bytes:4*GiB,slots:4,fe:0};
  assert.equal(demand(used),4*GiB,'the pending fixed step withholds all free slots');
  assert.equal(demand(used,0,0),6*GiB,'only the running step case is completion demand');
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
 let adjustments=0,samples=0;const bounds:string[]=[];
 const state={stopping:false,summaryWritten:false,reservation:{active:()=>true},account:()=>{},outranked:()=>true,outrankedNow:true,
  running:new Map([['idle',idle],['active',active],['fixed',fixed]]),sampleStep:()=>{samples++;},
  tokensOf:(name:string)=>name==='active'?1:0,peakReservation,limitOf:()=>4*GiB,nearGrant:()=>GiB/16,growthOf:()=>GiB,MIB:2**20,
  feedSteps:()=>{},applyBound:(name:string)=>bounds.push(name),adjustMemory:()=>{adjustments++;},stop:()=>assert.fail('active reservation rejected'),
 };
 const sample=runInContext('('+policy('watchMemory')+')',createContext(state)) as ()=>void;
 sample();assert.equal(idle.extra,peakReservation([128*2**20]));assert.equal(idle.want,0);
 assert.equal(active.extra,3*GiB);assert.equal(fixed.extra,3*GiB);assert.equal(adjustments,1);assert.equal(samples,3);
 assert.deepEqual(bounds,['idle','active','fixed']);
 idle.charge=0;sample();assert.equal(idle.extra,peakReservation([1]));
 state.outrankedNow=false;idle.extra=3*GiB;sample();assert.equal(idle.extra,3*GiB,'ordinary sampling retains the existing grant policy');
});

test('a rejected growth retains the observation stack before the runner stops',async()=>{
  const run=controlledGrowth(),error=Error('supplied memory read EIO');
  const stopped=assert.rejects(run.closed,/memory: supplied memory read EIO/);
  run.adjust();run.rejectFirst(error);await stopped;
  assert.equal(run.state.stopping,true);assert.deepEqual(run.reports,[error.stack+'\n']);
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
  const next = {name:'wide',bytes:3 * GiB,phaseSized:true,basis:'measured',resolve:ack.resolve,reject:ack.reject};
  const phases:{current:{name:string;bytes:number};finished:unknown[];next?:typeof next;applying?:Promise<void>} =
    {current:{name:'small',bytes:GiB},finished:[],next};
  const running = {phase:phases,scope,charge:0,extra:0,want:0,grown:0};
  let reserved = 2 * GiB;
  const grant = () => phases.current.bytes + running.extra;
  const context = createContext({
    running:new Map([['step',running]]), sampleStep:()=>{}, grantOf:grant, runawayBound:(bytes:number)=>2 * bytes,
    nearGrant:()=>0, used:()=>({bytes:grant()}), reserved:()=>reserved, stopping:false,
    phaseRecord:()=>({ended_at:'verified'}), phaseReturnBytes:0, process:{stderr:{write:()=>{}}},
    gib:String, caseCosts:null, stop:assert.fail, isCommandExit:()=>false, setImmediate:()=>{}, schedule:()=>{},
  });
  const advance = runInContext('('+policy('advancePhases')+')', context) as () => void;
  advance();
  assert.equal(running.want, 2 * GiB);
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

// Between steps (#1118). Turns of the event loop until `ready`, bounded.
async function until(ready:()=>boolean,what:string){
  for(let turn=0;turn<200&&!ready();turn++)await new Promise(resolve=>setImmediate(resolve));
  assert.ok(ready(),what);
}

// The 11-28 04:28 run (here-8c2d1a8348fa): its tooling step ended, nothing
// runs, and its next step, tests, forecasts 13 GiB beside the 12 it holds.
const between=(options:Parameters<typeof controlledGrowth>[0]={})=>{
  const run=controlledGrowth({allocated:12*GiB,...options});
  run.state.memoryWanted=13*GiB;run.state.used=()=>({bytes:0});
  return run;
};

test('an agent-rank run between steps that cannot grow now gives back all but a block and asks at its own arrival',async()=>{
  const run=between({retains:false});
  run.adjust();
  assert.deepEqual(run.tries,[GiB],'one decision, as a request arriving now, first');assert.deepEqual(run.calls,[]);
  await until(()=>run.calls.length===1,'the arrival growth is asked once the give-back is written');
  assert.deepEqual(run.shrinks,[11*GiB]);assert.equal(run.allocated(),GiB);
  assert.deepEqual(run.calls,[12*GiB]);assert.deepEqual(run.arrivals,[true]);assert.deepEqual(run.kinds,[false]);
  for(let i=0;i<4;i++)run.adjust();
  assert.deepEqual([run.tries,run.shrinks,run.calls],[[GiB],[11*GiB],[12*GiB]],'a waiting arrival is not asked or given back again');
  run.grantFirst();await run.closed;
  assert.equal(run.allocated(),13*GiB);assert.equal(run.state.arrival,false,'the next step fits: ordinary adjustment resumes');
  assert.equal(run.maximumActive(),1);assert.deepEqual(run.reports.filter(line=>!line.startsWith('-- memory: no step runs')),[]);
});

test('a shortfall left after an admitted arrival growth is asked again, never paid for with the granted bytes',async()=>{
  // Block-aligned: the 12 GiB arrival leaves no slack, and the forecast rises
  // 10 MiB while it waits, so 13 GiB + 10 MiB is wanted once it is granted.
  const run=between({retains:false});
  run.adjust();await until(()=>run.calls.length===1,'the arrival growth is asked');
  assert.deepEqual([run.tries,run.shrinks,run.calls],[[GiB],[11*GiB],[12*GiB]]);
  run.state.memoryWanted=13*GiB+10*2**20;run.probesAdmit(true);
  run.grantFirst();await run.closed;
  assert.deepEqual(run.shrinks,[11*GiB],'the granted 12 GiB is never given back for the residual');
  assert.deepEqual(run.tries,[GiB,GiB],'the residual goes through the one ask');
  assert.equal(run.allocated(),14*GiB);assert.equal(run.state.arrival,false);
});

test('a landing-rank run between steps keeps its promise and grows at its admitted place, as before',async()=>{
  const run=between({retains:true});
  run.adjust();
  assert.deepEqual(run.tries,[]);assert.deepEqual(run.shrinks,[]);
  assert.deepEqual(run.calls,[GiB]);assert.deepEqual(run.arrivals,[false]);assert.equal(run.allocated(),12*GiB);
  run.grantFirst();await run.closed;
  assert.equal(run.allocated(),13*GiB);assert.equal(run.state.memoryRecord.shrinks,0);assert.deepEqual(run.reports,[]);
});

test('an agent-rank run between steps whose growth fits now grows directly, with no give-back',async()=>{
  const run=between({retains:false,tryAdmits:true});
  run.adjust();
  assert.deepEqual(run.tries,[GiB]);
  await run.closed;
  assert.equal(run.allocated(),13*GiB);assert.deepEqual(run.shrinks,[]);assert.deepEqual(run.calls,[]);
  assert.equal(run.state.memoryRecord.growths,1);assert.equal(run.state.memoryRecord.shrinks,0);
  // Back-to-back steps: the next one waits again and fits again, with no churn.
  run.state.memoryWanted=14*GiB;run.adjust();await until(()=>!run.state.betweenSteps,'the second probe settles');
  assert.deepEqual(run.tries,[GiB,GiB]);assert.deepEqual(run.shrinks,[]);assert.equal(run.allocated(),14*GiB);
});

test('an admitted-place ticket left when the last agent-rank step ends is withdrawn before the run asks at its arrival',async()=>{
  const run=between({retains:false,deferAll:true});
  run.state.running.set('tooling',{draining:false,want:0});
  run.adjust();
  assert.deepEqual(run.calls,[GiB]);assert.deepEqual(run.arrivals,[false]);assert.deepEqual(run.tries,[],'with a step running nothing changes');
  run.state.running.clear();run.adjust();
  assert.deepEqual(run.cancelled,[GiB],'unstarted work never keeps the admitted place');
  await until(()=>run.calls.length===2,'the arrival growth replaces it');
  assert.deepEqual(run.tries,[GiB]);assert.deepEqual(run.shrinks,[11*GiB]);
  assert.deepEqual(run.calls,[GiB,12*GiB]);assert.deepEqual(run.arrivals,[false,true]);
  run.grantFirst();await run.closed;assert.equal(run.allocated(),13*GiB);assert.equal(run.maximumActive(),1);
});

test('started work that wants memory withdraws an arrival ticket rather than wait behind it',async()=>{
  const run=between({retains:false,deferAll:true});
  run.adjust();await until(()=>run.calls.length===1,'the arrival growth is asked');
  run.state.running.set('started',{draining:false,want:2*GiB});run.adjust();
  assert.deepEqual(run.cancelled,[12*GiB]);
  await until(()=>run.calls.length===2,'started work asks at the admitted place');
  assert.deepEqual(run.arrivals,[true,false]);
  run.grantFirst();await run.closed;
});

// The ledger's own decision on the 11-28 04:31:39 census (the landing build's
// wait record in ~/.cache/nts-gate/admission/history/2026-11-28.jsonl): the
// queue, the room it saw, and what the run held, before and after this rule.
test('replay of the 11-28 04:31 census: the run\'s one ask arrives behind the queue, so it gives back its idle promise and the queue is admitted',()=>{
  const available=18329718784,pending=13822036640,floor=2147483648,run={bytes:12884901888,used:259556704};
  const room=available-pending-floor;assert.equal(room,2360198496,'the recorded room');
  const behind:Queued[]=[
    {id:'1049 candidate nts-dev compiler',bytes:6305087488,priority:'agent',seq:10},
    ...[11,12,13,14,15].map(seq=>({id:`1049 prepared HIR ${seq}`,bytes:134217728,priority:'agent' as const,seq})),
    {id:'landing build of 9a92d81122fb',bytes:GiB,priority:'agent',seq:16},
  ];
  // Today: the run's growth for tests holds its admitted place (order 1).
  const today=admissible(room,[{id:'run',bytes:GiB,priority:'agent',seq:30,order:1,grows:'run-entry'},...behind]);
  assert.deepEqual([...today],['run'],'nothing behind the run is admitted');
  // After: its one ask for the gap arrives now, behind the jobs that came
  // first; the compiler heads them and does not fit, so the ask is refused,
  // where at the admitted place (today) the same 1 GiB was admitted.
  const probe:Queued={id:'probe',bytes:GiB,priority:'agent',seq:31,grows:'run-entry'};
  assert.ok(probe.bytes<=room,'the gap alone fits the room');
  assert.ok(!admissible(room,[...behind,probe]).has('probe'),'the probe is refused at its arrival');
  // Refused, the run holds one block, and asks for 12 GiB at its own arrival.
  const promise=(bytes:number)=>Math.max(0,bytes-run.used);
  const after=room+promise(run.bytes)-promise(GiB);
  const admitted=admissible(after,[{id:'run',bytes:12*GiB,priority:'agent',seq:30,grows:'run-entry'},...behind]);
  assert.deepEqual([...admitted].sort(),behind.map(q=>q.id).sort(),'every job that waited behind the run is admitted');
  assert.ok(after-behind.reduce((sum,q)=>sum+q.bytes,0)<12*GiB,'the run waits for its step behind them');
  // A landing that arrives later still goes first, whatever the agents hold.
  const landing:Queued={id:'landing',bytes:5*GiB,priority:'landing',seq:40};
  assert.equal([...admissible(after,[landing,{id:'run',bytes:12*GiB,priority:'agent',seq:30,grows:'run-entry'},...behind])][0],'landing');
});
