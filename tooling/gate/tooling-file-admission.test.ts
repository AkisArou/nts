import assert from 'node:assert/strict';
import {test} from 'node:test';
import {join,resolve} from 'node:path';
import {fileURLToPath} from 'node:url';
import {toolingFileDispatch,toolingFileResults} from './tooling-file-admission.ts';
import {toolingEntryFiles,readToolingRequest,TOOLING_SELF_TEST_FILE} from './tooling-test-runner.ts';
import {discoverToolingTests} from './tooling-discovery.ts';
import type {ToolingFileReply} from './tooling-file-worker.ts';
import type {ToolingTimes} from './tooling-runner.ts';
import {WORKER_ROLE_VARIABLES,workerRoleValues,residentWorkerComponent} from '../census/worker-identity.ts';
import {PressureError,readStepInstrument,ToolingInstrumentError} from './step-result.ts';
import {testScratch} from './test-scratch.ts';
import {childSlice,newToolingSlice,toolingSlice,toolingSliceArgs,unitComponent} from './tooling-slice.ts';

const files=['/repo/a.test.ts','/repo/b.test.ts'];
const times:ToolingTimes={version:1,wallMs:1,concurrency:2,files:[]};
const reply=(path:string,status:0|1|2,completedFailures=0):ToolingFileReply=>({path,bucket:'tooling',result:{status,completedFailures}});

test('tooling file slices retain the common resident worker ancestry',()=>{
  let parent=newToolingSlice();
  for(const component of ['w',unitComponent('r'),unitComponent('c'),'w0','w10']){
    parent=childSlice(parent,component);
    assert.equal(toolingSlice({NTS_TOOLING_SLICE:parent}),parent);
  }
  assert.equal(toolingSliceArgs({NTS_TOOLING_SLICE:parent},'agent')[0],'--slice='+parent);
  assert.ok(newToolingSlice(false,{NTS_TOOLING_SLICE:parent}).startsWith(parent.slice(0,-6)+'-r'));
  assert.throws(()=>toolingSlice({NTS_TOOLING_SLICE:'app.slice'}),/invalid tooling slice/);
  for(const suffix of ['w00','w_','wA','w'+'z'.repeat(32),'c123','foreign'])assert.throws(()=>toolingSlice({NTS_TOOLING_SLICE:childSlice(parent,suffix)}),/invalid tooling slice/);
  assert.equal(residentWorkerComponent(36),'w10');
  assert.deepEqual(Object.keys(workerRoleValues({pool:'1',workerGroup:'/worker'})).sort(),['NTS_CENSUS_POOL_WORKER','NTS_CENSUS_WORKER_GROUP']);
  assert.ok(WORKER_ROLE_VARIABLES.includes('NTS_CENSUS_POOL_WORKER'));
});

test('completed assertions survive an unfinished file and retain the hang diagnostic',t=>{
  const root=testScratch(t,'tooling-file-results'),frame=join(root,'instrument.json');
  const env={NTS_GATE_STEP:'tooling',NTS_GATE_STEP_ATTEMPT:'files',NTS_GATE_STEP_RESULT:frame};
  const result=toolingFileResults(files,[reply(files[0]!,1,2),reply(files[1]!,2)],times,env);
  assert.equal(result.status,1);assert.equal(result.completedFailures,2);
  const instrument=readStepInstrument(frame,'tooling','files');
  assert.equal(instrument?.kind,'hung');assert.equal(instrument?.verdict,'FAIL');assert.equal(instrument?.completedFailures,2);
  assert.match(instrument!.reason,/b\.test\.ts/);
});

test('missing and broken file observations cannot manufacture a successful collector',()=>{
  assert.throws(()=>toolingFileResults(files,[reply(files[0]!,0)],times),/missing tooling file result/);
  assert.throws(()=>toolingFileResults(files,[reply(files[0]!,0),{path:files[1]!,bucket:'infrastructure-error',why:'lost observer'}],times),/lost observer/);
  const failed=toolingFileResults(files,[reply(files[0]!,1,1)],times,{},Error('worker retirement failed'));
  assert.equal(failed.status,1);assert.equal(failed.completedFailures,1);
  assert.match(failed.observationFailure!.reason,/missing tooling file result/);
  assert.match(failed.observationFailure!.reason,/worker retirement failed/);
});

test('a file must answer once under its owned identity',()=>{
  assert.throws(()=>toolingFileResults(files,[reply(files[0]!,0),reply(files[0]!,0)],times),/duplicate or unowned/);
  assert.throws(()=>toolingFileResults(files,[reply('/unowned.test.ts',0)],times),/duplicate or unowned/);
  assert.deepEqual(toolingFileResults(files,files.map(file=>reply(file,0)),times),{status:0,completedFailures:0,times});
});

test('dispatch preserves the unchanged collector inventory on full and narrowed selections',()=>{
  const root=fileURLToPath(new URL('../..',import.meta.url)),collected=discoverToolingTests(root).files;
  const narrowed=collected.filter(path=>path==='tooling/gate/tooling-file-admission.test.ts'||path==='tooling/gate/tooling-runner.test.ts');
  assert.equal(narrowed.length,2);
  for(const selected of [collected,narrowed]){
    const dispatched=toolingFileDispatch(selected,'tooling',root);
    assert.equal(dispatched.length,selected.length);
    assert.deepEqual([...dispatched].sort(),selected.map(path=>resolve(root,path)).sort());
    assert.equal(new Set(dispatched).size,selected.length);
    const entries=toolingEntryFiles({files:dispatched,selectorSelfTest:'include',complete:'/report',nonce:'inventory'});
    assert.deepEqual(entries.filter(path=>path!==TOOLING_SELF_TEST_FILE).sort(),[...dispatched].sort());
    assert.equal(entries.filter(path=>path===TOOLING_SELF_TEST_FILE).length,1,'the selector command is dispatched exactly once');
    assert.deepEqual(toolingEntryFiles({files:entries,selectorSelfTest:'include',complete:'/report',nonce:'inventory'}),entries);
  }
  assert.throws(()=>toolingFileDispatch([narrowed[0]!,resolve(root,narrowed[0]!)],'tooling',root),/duplicate tooling file dispatch/);
  assert.throws(()=>toolingFileDispatch(['../escaped.test.ts'],'tooling',root),/outside its source tree/);
});

test('selector worker requests refuse foreign command paths and preserve private pressure observations',()=>{
  const request={files:[TOOLING_SELF_TEST_FILE],complete:'/report',nonce:'selector',selectorSelfTest:'only'};
  assert.equal(readToolingRequest(request).selectorSelfTest,'only');
  assert.throws(()=>readToolingRequest({...request,files:['/foreign/owed.mjs']}),/invalid tooling worker request fields/);
  assert.throws(()=>readToolingRequest({...request,selectorSelfTest:'other'}),/invalid tooling worker request fields/);
  const instrument={version:1 as const,verdict:'INSTRUMENT' as const,kind:'memory-pressure' as const,step:'tooling-file',attempt:'private',reason:'owned selector pressure'};
  const row:ToolingFileReply={path:files[1]!,bucket:'infrastructure-error',why:'no selector completion',instrument};
  assert.throws(()=>toolingFileResults(files,[reply(files[0]!,0),row],times),error=>error instanceof PressureError&&/owned selector pressure/.test(error.message));
  assert.equal(toolingFileResults(files,[reply(files[0]!,1,1),row],times).status,1);
});

test('pressure retains its retry meaning and cannot erase a completed FAIL',()=>{
  const pressure=new PressureError('actual enclosing cap');
  assert.throws(()=>toolingFileResults(files,[reply(files[0]!,0)],times,{},pressure),error=>error===pressure);
  const failed=toolingFileResults(files,[reply(files[0]!,1,1)],times,{},pressure);
  assert.equal(failed.status,1);assert.equal(failed.completedFailures,1);
  const corrupt={path:files[1]!,bucket:'tooling',result:{status:0,completedFailures:-1}} as ToolingFileReply;
  assert.equal(toolingFileResults(files,[corrupt,reply(files[0]!,1,1)],times).status,1);
});

test('a step whose files the user manager alone held is a user-manager instrument; beside any other problem it holds, beside a failure it is FAIL',()=>{
  const held=(path:string):ToolingFileReply=>({path,bucket:'infrastructure-error',why:'UserBusUnreachableError: stack',instrument:{version:1,verdict:'INSTRUMENT',kind:'user-manager',
    step:'tooling-file',attempt:'private',reason:'named in the run\'s environment: systemd user bus unreachable: systemd-run --user --unit=a: Failed to start transient service unit: Connection timed out (its unit never started)'}});
  assert.throws(()=>toolingFileResults(files,[reply(files[0]!,0),held(files[1]!)],times),(error:unknown)=>{
    assert.ok(error instanceof ToolingInstrumentError);assert.equal(error.kind,'user-manager');
    assert.match(error.message,/^the user manager did not answer:\n\S*b\.test\.ts: named in the run's environment: systemd user bus unreachable/);
    return true;
  });
  assert.throws(()=>toolingFileResults(files,files.map(held),times),(error:unknown)=>error instanceof ToolingInstrumentError&&error.kind==='user-manager');
  // Any other unfinished observation beside it: a person decides.
  assert.throws(()=>toolingFileResults(files,[held(files[0]!),{path:files[1]!,bucket:'infrastructure-error',why:'lost observer'}],times),
    (error:unknown)=>error instanceof ToolingInstrumentError&&error.kind==='tooling-setup'&&/lost observer/.test(error.message)&&/systemd user bus unreachable/.test(error.message));
  // A neighbour's completed failure is the change's: the step FAILs, its hold kept as a diagnostic.
  const red=toolingFileResults(files,[reply(files[0]!,1,1),held(files[1]!)],times);
  assert.equal(red.status,1);assert.equal(red.completedFailures,1);assert.match(red.observationFailure!.reason,/systemd user bus unreachable/);
});
