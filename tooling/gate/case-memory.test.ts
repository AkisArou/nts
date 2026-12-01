import test from 'node:test';
import assert from 'node:assert/strict';
import {CaseMemoryLease,caseIdentity,caseMemoryKey,type CaseMemoryEffects} from './case-memory.ts';
import {CgroupDeparted} from './host-observations.ts';
import {startTestUnit} from './test-unit.ts';
import {existsSync} from 'node:fs';
import {join} from 'node:path';
import {hostObservations} from './host-observations.ts';
import {MemoryRun} from '../census/worker-memory.ts';
import {testScratch} from './test-scratch.ts';
import {fixtureEnvironment} from './test-environment.ts';
import {ownMemory} from './test-memory.ts';
import {waitFor} from './test-wait.ts';

const MiB=2**20;
function fixture(){
  const identity={step:'benches',backend:'llvm',path:'benchmarks/cases/heavy'};
  const samples=new Map<string,{charge:number;peak:number;closed:number}>();
  const effects:CaseMemoryEffects={open:group=>{
    const row=samples.get(group);assert.ok(row,'fixture owns every meter');
    return {charge:()=>row.charge,peak:()=>row.peak,close:()=>{row.closed++;}};
  }};
  return {identity,samples,lease:new CaseMemoryLease(identity,effects)};
}

test('case identity stays the same across compiler and content changes',()=>{
  const context={project:'/source/benchmarks/cases/heavy',backend:'llvm',binary:'old',source:'old'};
  const before=caseIdentity('benches',context,'/source');
  assert.deepEqual(caseIdentity('benches',{...context,binary:'new',source:'new'},'/source'),before);
  assert.deepEqual(caseIdentity('benches',{...context,project:'benchmarks/./cases/../cases/heavy'},'/source'),before);
  assert.notEqual(caseMemoryKey(before),caseMemoryKey({...before,backend:'c'}));
  assert.notEqual(caseMemoryKey(before),caseMemoryKey({...before,step:'dex'}));
  assert.throws(()=>caseIdentity('benches',{project:'/outside'},'/source'),/outside its source tree/);
  assert.throws(()=>caseIdentity('benches',{project:'tests/../../outside'},'/source'),/outside its source tree/);
  assert.deepEqual(caseIdentity('benches',{scope:'step'},'/source'),{step:'benches',backend:'',path:'@step'});
  assert.throws(()=>caseIdentity('benches',{scope:'step',project:'tests/fixture'},'/source'),/step lease cannot also name a case/);
});

for(const retainedPeak of [false,true])test(`an attached departed worker retires once and keeps its observed peak (descriptor retained=${retainedPeak})`,()=>{
  const identity={step:'benches',backend:'llvm',path:'benchmarks/cases/heavy'};
  let gone=false,closed=0;
  const group='/workers/exited',departed=()=>new CgroupDeparted(group,Error('worker exited'));
  const lease=new CaseMemoryLease(identity,{open:()=>({
    charge:()=>{if(gone)throw departed();return 40*MiB;},
    peak:()=>{if(gone&&!retainedPeak)throw departed();return (gone?70:50)*MiB;},
    close:()=>{closed++;},
  })});
  lease.attach(group,2**30);gone=true;lease.sample();lease.sample();lease.retire(group);
  assert.equal(lease.charge,0);assert.equal(lease.capBytes,0);assert.deepEqual(lease.groups,[]);
  lease.close();assert.equal(closed,1);
  assert.equal(lease.peak,(retainedPeak?70:50)*MiB);
});

test('only the departure of an already attached exact group can retire a meter',()=>{
  const identity={step:'benches',backend:'llvm',path:'benchmarks/cases/heavy'};
  const effects:CaseMemoryEffects={open:group=>{throw new CgroupDeparted(group,Error('never existed'));}};
  const unopened=new CaseMemoryLease(identity,effects);
  assert.throws(()=>unopened.attach('/workers/unopened',2**30),CgroupDeparted);
  assert.deepEqual(unopened.groups,[]);
  let failure:unknown;
  const attached=new CaseMemoryLease(identity,{...effects,open:()=>({charge:()=>{if(failure)throw failure;return 1;},peak:()=>1,close:()=>{}})});
  attached.attach('/workers/attached',2**30);
  for(const error of [new CgroupDeparted('/workers/step-boundary',Error('missing boundary')),Object.assign(Error('unclassified missing observation'),{code:'ENOENT'}),Object.assign(Error('permission denied'),{code:'EACCES'})]){
    failure=error;assert.throws(()=>attached.sample(),value=>value===error);
  }
  failure=undefined;attached.close();
});

test('a real worker cgroup removed between samples keeps its case peak without failing the collector',async t=>{
  const root=testScratch(t,'case-worker-departure'),ready=join(root,'ready.json');
  const env=fixtureEnvironment(t,ownMemory(join(root,'memory'),{resident:{kind:'live'},scopePeak:{kind:'live'}}));
  const host=hostObservations(env),run=new MemoryRun({id:'case-departure',budgetBytes:256*MiB});
  const worker=run.worker('owned',256*MiB),identity={step:'benches',backend:'llvm',path:'benchmarks/cases/departure'};
  const lease=new CaseMemoryLease(identity,{open:group=>{
    const meter=host.scopeMemoryPeak(group);assert.equal(meter.resettable,true);meter.reset();
    return {charge:()=>host.cgroupCharge(group),peak:()=>meter.read(),close:()=>meter.close()};
  }});
  const code=`import {watch} from 'node:fs';import {durableRecord} from ${JSON.stringify(new URL('./durable-record.ts',import.meta.url).href)};
globalThis.bytes=Buffer.alloc(32*1024**2,7);watch(${JSON.stringify(root)},()=>{});durableRecord(${JSON.stringify(ready)},{allocated:globalThis.bytes.length});`;
  const scope=worker.scope(process.execPath,['--input-type=module','-e',code],env);
  const {ended,stopped}=startTestUnit(scope.argv.slice(1),{env:scope.env});
  try{
    await waitFor('the owned worker allocation',()=>existsSync(ready),{stopped});
    lease.attach(worker.group,256*MiB);assert.ok(lease.peak>=32*MiB);
    const peak=lease.peak;worker.close();await ended;
    await waitFor('the owned worker cgroup removal',()=>{
      try{host.cgroupCharge(worker.group);return false;}
      catch(error){if(error instanceof CgroupDeparted&&error.group===worker.group)return true;throw error;}
    });
    lease.sample();lease.close();assert.deepEqual(lease.groups,[]);
    assert.ok(lease.peak>=peak);
    assert.throws(()=>host.scopeMemoryPeak(worker.group),CgroupDeparted,'a previously observed group stays departed when reopened');
    host.cgroupCharge(run.group);
    run.close();assert.throws(()=>host.cgroupCharge(run.group),CgroupDeparted,'a missing step boundary remains fatal');
  }finally{worker.close();run.close();try{await ended;}finally{lease.close();}}
});

test('a case is measured, never sized: its hard cap is its kernel bound, and it keeps its own peak',()=>{
  const f=fixture(),row={charge:40*MiB,peak:50*MiB,closed:0};f.samples.set('/workers/a',row);
  f.lease.attach('/workers/a',6*2**30);
  row.charge=400*MiB;row.peak=450*MiB;f.lease.sample();
  assert.equal(f.lease.charge,400*MiB);assert.equal(f.lease.capBytes,6*2**30);
  row.charge=10*MiB;f.lease.close();f.lease.close();
  assert.equal(f.lease.peak,450*MiB);assert.equal(f.lease.key,caseMemoryKey(f.identity));
  assert.equal(row.closed,1);
});

test('concurrent roots sum live charges, while nested scopes stay inside one case cap',()=>{
  const f=fixture();
  for(const [group,charge] of [['/workers/a',200*MiB],['/workers/a/nested',100*MiB],['/workers/b',300*MiB]] as const)f.samples.set(group,{charge,peak:charge,closed:0});
  f.lease.attach('/workers/a',2**30);f.lease.attach('/workers/a/nested',512*MiB);f.lease.attach('/workers/b',2**30);
  assert.equal(f.lease.charge,500*MiB);assert.equal(f.lease.capBytes,2*2**30);
  assert.throws(()=>f.lease.attach('/workers/a/too-large',2*2**30),/exceeds its enclosing case/);
  f.lease.close();assert.equal(f.lease.peak,500*MiB);
});
