import assert from 'node:assert/strict';
import {test} from 'node:test';
import {existsSync,mkdirSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import type {SpawnSyncReturns} from 'node:child_process';
import {ownedSliceTeardown,registerOwnedTeardown} from './owned-slice-teardown-fixture.ts';
import {completedHostFault} from './tooling-test-runner.ts';
import {userManager,UserManagerError,type UserManagerSpawn} from './user-manager.ts';
import {testScratch} from './test-scratch.ts';
import {newToolingSlice} from './tooling-slice.ts';

/** A well-formed fixture slice name; the canned manager owns its answers. */
const SLICE=newToolingSlice(true,process.env);

const TIMED_OUT={status:1,stderr:'Call failed: Connection timed out\n'};
/** The manager's systemctl over canned replies, recording each call. */
function manager(reply:(args:readonly string[])=>{status:number;stdout?:string;stderr?:string}){
  const calls:string[][]=[];
  const spawn:UserManagerSpawn=(_command,args)=>{
    const call=args.slice(1);calls.push(call);const answer=reply(call);
    return {pid:1,output:[],stdout:answer.stdout??'',stderr:answer.stderr??'',status:answer.status,signal:null} as SpawnSyncReturns<string>;
  };
  const systemctl=(args:readonly string[])=>userManager('systemctl',args,{phase:args[0]==='stop'?'tooling-cleanup':'tooling-setup'},spawn);
  return {calls,spawn,systemctl};
}
/** A fixture scratch whose run armed one backstop. */
function armed(t:Parameters<typeof testScratch>[0],backstop='nts-tmp0.service',name='own'){
  const scratch=join(testScratch(t,'owned-teardown'),name),run=join(scratch,'run');mkdirSync(run,{recursive:true});
  writeFileSync(join(run,'temporary-owner-00000000-0000-4000-8000-000000000000.json'),JSON.stringify({backstop}));
  return {scratch,run,backstop};
}

test('an unanswering user manager across the stop and every query stays a host-state fault, and keeps the scratch it could not clear',async t=>{
  const {scratch,run}=armed(t),{calls,spawn,systemctl}=manager(()=>TIMED_OUT);
  const teardown=ownedSliceTeardown({env:()=>undefined,slice:()=>SLICE,units:()=>['nts-owner.service'],runs:()=>[run],scratch,systemctl,spawn});
  const failure=await teardown().then(()=>undefined,(error:unknown)=>error);
  assert.ok(failure instanceof UserManagerError,String(failure));
  assert.match(failure.message,/unanswered \d+ time\(s\)/);
  assert.match(failure.message,/stopping nts-owner\.service/);
  assert.match(failure.message,/kept .*own: the fixture's units were not confirmed gone/);
  assert.equal(completedHostFault({details:{error:{failureType:'hookFailed',cause:failure}}}),failure,'the runner holds the file, never counts a failure');
  assert.equal(existsSync(scratch),true,'departure unconfirmed: nothing is removed');
  assert.ok(calls.length>=4,JSON.stringify(calls));
});

test('a backstop still running after its owner is a failure, drained before its scratch is removed',async t=>{
  const {scratch,run,backstop}=armed(t);let stopped=false,removedBeforeDrain=false;
  const {systemctl,spawn}=manager(args=>{
    if(args[0]==='stop'&&args[1]===backstop){removedBeforeDrain=!existsSync(scratch);stopped=true;return {status:0};}
    if(args[0]==='show'&&args[1]===backstop)return {status:0,stdout:stopped?'inactive\n':'deactivating\n'};
    return {status:0,stdout:'inactive\n'};
  });
  const teardown=ownedSliceTeardown({env:()=>undefined,slice:()=>SLICE,runs:()=>[run],scratch,systemctl,spawn});
  await assert.rejects(teardown(),(error:unknown)=>{
    assert.ok(!(error instanceof UserManagerError));
    assert.match(String(error),new RegExp(`armed backstop after the stops: ${backstop} is still deactivating`));
    return true;
  });
  assert.equal(stopped,true);assert.equal(removedBeforeDrain,false,'the scratch outlived the drain');
  assert.equal(existsSync(scratch),false,'departure confirmed after the drain: the scratch is removed');
});

test('a backstop that does not drain keeps its scratch, named beside the ordering failure',async t=>{
  const {scratch,run,backstop}=armed(t);
  const {systemctl,spawn}=manager(args=>args[0]==='show'&&args[1]===backstop?{status:0,stdout:'deactivating\n'}:{status:0,stdout:'inactive\n'});
  const teardown=ownedSliceTeardown({env:()=>undefined,slice:()=>SLICE,runs:()=>[run],scratch,systemctl,spawn});
  await assert.rejects(teardown(),/is still deactivating.*after its drain: still deactivating.*kept /s);
  assert.equal(existsSync(scratch),true);
});

test('an unanswered call beside a real failure is a failure, and the teardown runs once',async t=>{
  const {scratch,run,backstop}=armed(t);let shows=0;
  const {systemctl,spawn}=manager(args=>{
    if(args[0]==='stop'&&args[1]==='nts-owner.service')return TIMED_OUT;
    if(args[0]==='show'&&args[1]===backstop){shows++;return {status:0,stdout:shows>1?'inactive\n':'active\n'};}
    return {status:0,stdout:'inactive\n'};
  });
  const teardown=ownedSliceTeardown({env:()=>undefined,slice:()=>SLICE,units:()=>['nts-owner.service'],runs:()=>[run],scratch,systemctl,spawn});
  const first=await teardown().then(()=>undefined,(error:unknown)=>error);
  assert.ok(first instanceof AggregateError&&!(first instanceof UserManagerError),String(first));
  assert.equal(completedHostFault({details:{error:{failureType:'hookFailed',cause:first}}}),undefined);
  assert.equal(await teardown().then(()=>undefined,(error:unknown)=>error),first,'a second call returns the first outcome');
  assert.equal(existsSync(scratch),false);
});

test('a clean departure removes the scratch and reports nothing',async t=>{
  const {scratch,run}=armed(t),{systemctl,spawn}=manager(()=>({status:0,stdout:'inactive\n'}));
  await ownedSliceTeardown({env:()=>undefined,slice:()=>SLICE,runs:()=>[run],scratch,systemctl,spawn})();
  assert.equal(existsSync(scratch),false);
});

test('a lost slice stop reply with the slice still deactivating stays a host-state fault: no backstop is accused or stopped, and the scratch stays',async t=>{
  const {scratch,run,backstop}=armed(t);
  const {calls,systemctl,spawn}=manager(args=>{
    if(args[0]==='stop'&&args[1]===SLICE)return TIMED_OUT;
    if(args[0]==='show'&&args[1]===SLICE)return {status:0,stdout:'deactivating\n'};
    if(args[0]==='show'&&args[1]===backstop)return {status:0,stdout:'active\n'};
    return TIMED_OUT;
  });
  const teardown=ownedSliceTeardown({env:()=>undefined,slice:()=>SLICE,runs:()=>[run],scratch,systemctl,spawn});
  const failure=await teardown().then(()=>undefined,(error:unknown)=>error);
  assert.ok(failure instanceof UserManagerError,String(failure));
  assert.doesNotMatch(failure.message,/armed backstop|still deactivating/);
  assert.match(failure.message,/kept .*own: the fixture's units were not confirmed gone/);
  assert.equal(completedHostFault({details:{error:{failureType:'hookFailed',cause:failure}}}),failure);
  assert.deepEqual(calls.filter(call=>call.includes(backstop)),[],'the backstop is neither queried nor stopped before its owner is confirmed gone');
  assert.equal(existsSync(scratch),true);
});

test('an answered slice stop that leaves the slice going is a failure, and the scratch stays',async t=>{
  const {scratch,run}=armed(t);
  const {systemctl,spawn}=manager(args=>args[0]==='show'&&args[1]===SLICE?{status:0,stdout:'deactivating\n'}:{status:0,stdout:'inactive\n'});
  const teardown=ownedSliceTeardown({env:()=>undefined,slice:()=>SLICE,runs:()=>[run],scratch,systemctl,spawn});
  const failure=await teardown().then(()=>undefined,(error:unknown)=>error);
  assert.ok(failure instanceof Error&&!(failure instanceof UserManagerError),String(failure));
  assert.match(String(failure),/after its stop: still deactivating/);
  assert.equal(existsSync(scratch),true);
});

test('fixtures on one test share one hook: a host-state fault in the later one still lets the earlier one clear, and stays a host-state fault',async t=>{
  const hooks:(()=>void|Promise<void>)[]=[],owner={after(fn:()=>void|Promise<void>){hooks.push(fn);}};
  const first=armed(t,'nts-tmp1.service','first'),second=armed(t,'nts-tmp2.service','second');
  const firstSlice=newToolingSlice(true,process.env),secondSlice=newToolingSlice(true,process.env);
  assert.notEqual(firstSlice,secondSlice);
  const clean=manager(()=>({status:0,stdout:'inactive\n'}));
  const lost=manager(args=>{
    if(args[0]==='stop'&&args[1]===secondSlice)return TIMED_OUT;
    if(args[0]==='show'&&args[1]===secondSlice)return {status:0,stdout:'deactivating\n'};
    return TIMED_OUT;
  });
  registerOwnedTeardown(owner,ownedSliceTeardown({env:()=>undefined,slice:()=>firstSlice,runs:()=>[first.run],scratch:first.scratch,systemctl:clean.systemctl,spawn:clean.spawn}));
  registerOwnedTeardown(owner,ownedSliceTeardown({env:()=>undefined,slice:()=>secondSlice,runs:()=>[second.run],scratch:second.scratch,systemctl:lost.systemctl,spawn:lost.spawn}));
  assert.equal(hooks.length,1,'one hook for every fixture of the test');
  const failure=await Promise.resolve().then(()=>hooks[0]!()).then(()=>undefined,(error:unknown)=>error);
  assert.ok(failure instanceof UserManagerError,String(failure));
  assert.equal(completedHostFault({details:{error:{failureType:'hookFailed',cause:failure}}}),failure);
  assert.equal(existsSync(second.scratch),true,'the unconfirmed fixture keeps its scratch');
  assert.equal(existsSync(first.scratch),false,'the earlier fixture still ran its teardown');
  assert.ok(clean.calls.some(call=>call[0]==='stop'&&call[1]===firstSlice),JSON.stringify(clean.calls));
});

test('an unconfirmed slice stop is terminal: a launch client that never ends is not awaited, and the typed fault surfaces with the slice\'s last state',async t=>{
  const {scratch,run,backstop}=armed(t);
  const {calls,systemctl,spawn}=manager(args=>{
    if(args[0]==='stop')return TIMED_OUT;
    if(args[0]==='show'&&args[1]===SLICE)return {status:0,stdout:'active\n'};
    return {status:0,stdout:'active\n'};
  });
  const parked=new Promise<never>(()=>{});
  let joinsAsked=false;
  const teardown=ownedSliceTeardown({env:()=>undefined,slice:()=>SLICE,runs:()=>[run],joins:()=>{joinsAsked=true;return [parked];},scratch,systemctl,spawn});
  const failure=await teardown().then(()=>undefined,(error:unknown)=>error);
  assert.ok(failure instanceof UserManagerError,String(failure));
  assert.match(failure.message,new RegExp(`${SLICE.replace(/[.]/g,'\\.')} last seen active`));
  assert.equal(completedHostFault({details:{error:{failureType:'hookFailed',cause:failure}}}),failure);
  assert.ok(calls.filter(call=>call[0]==='stop'&&call[1]===SLICE).length>=1,JSON.stringify(calls));
  assert.deepEqual(calls.filter(call=>call.includes(backstop)),[]);
  assert.equal(joinsAsked,false,'an unconfirmed stop never waits on its launch clients');
  assert.equal(existsSync(scratch),true,'kept for diagnosis');
});
