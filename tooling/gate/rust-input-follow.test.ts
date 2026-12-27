// A capture validated while its observer writes it (#1807) gives the report it
// gives validated from its file, byte for byte, and so the same coverage: with
// its capture followed beside the tests, waiting for room and validated after
// them, or never announced at all. Whatever the follower cannot vouch for (a
// finished receipt that is not its prepared receipt's replay, a root that is
// not the receipt's, a capture never published, or published as another file)
// fails rather than reports.
import assert from 'node:assert/strict';
import {test} from 'node:test';
import {execFileSync} from 'node:child_process';
import {createHash} from 'node:crypto';
import {mkdirSync,readFileSync,renameSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {gzipSync} from 'node:zlib';
import {durableRecord} from './durable-record.ts';
import {testScratch} from './test-scratch.ts';
import {testEnvironment} from './test-environment.ts';
import {prepareRustTestExecution,readPreparedRustTestExecution} from './rust-test-execution.ts';
import {validateRustInputCapture,type RustInputCapture} from './rust-input-validation.ts';
import {captureJob,captureJobCost,coverageOfCaptures,traceCaptures,trackedFrom,type TestReach} from './rust-input-coverage.ts';
import {captureSession,type CaptureJob,type CapturePool} from './rust-input-coverage-pool.ts';
import {followedJob,standIns} from './rust-input-coverage-pool-fixture.ts';
import {waitFor} from './test-wait.ts';
import type {CaptureArtifact,FileObserverReceipt,FollowedRead} from './file-input-observer.ts';
import type {InputSnapshot} from './module-closure.ts';

type Receipt=CaptureArtifact&{path:string};
const snapshot=(files:string[]):InputSnapshot=>({files,ownedFiles:files,moduleFiles:[],hostFiles:[],placingFiles:files,stagingFiles:files,directories:[],optionalFiles:[],memberships:[],projectMatches:[],observations:[]});
const fact=(text:string)=>({hex:Buffer.from(text).toString('hex'),error:0,truncated:false,null:false});
const reference=(path:string):Receipt=>{const bytes=readFileSync(path);return {path,sha256:createHash('sha256').update(bytes).digest('hex'),bytes:bytes.length};};
const native=(rows:unknown[])=>gzipSync(rows.map(row=>JSON.stringify(row)).join('\n')+'\n');
const ROOT_PID=42;
const reach:TestReach=changes=>[...new Set(changes.flatMap(change=>change.path==='declared.json'?['a declared reader']:[]))];

/**
 * One traced run as tests.mjs leaves it: Cargo's capture and one replayed
 * binary's, with the binary's prepared and finished receipts in its manifest.
 * The binary opens a declared file and two undeclared ones. `drift` publishes a
 * prepared receipt of another replay; `pid` finishes the receipt with another root.
 */
function tracedRun(t:Parameters<typeof testScratch>[0],name:string,options:{drift?:true;pid?:number}={}){
  const root=testScratch(t,name),trace=join(root,'.trace'),env=testEnvironment();
  mkdirSync(trace);mkdirSync(join(root,'src'));mkdirSync(join(root,'target'));mkdirSync(join(trace,'doctest-calls'));
  for(const file of ['declared.json','undeclared.json','other.json'])writeFileSync(join(root,file),file);
  const executable=join(root,'target','emitted'),artifacts=join(trace,'artifacts.json');
  writeFileSync(join(root,'src','lib.rs'),'');writeFileSync(join(root,'main.c'),'int main(void) { return 0; }\n');
  execFileSync('clang',[join(root,'main.c'),'-o',executable],{env,stdio:['ignore','pipe','pipe']});
  durableRecord(artifacts,{version:1,status:0,buildFinished:true,artifacts:[{reason:'compiler-artifact',filenames:[executable],package_id:'owned-control',
    executable,profile:{test:true},target:{name:'control',kind:['test'],src_path:join(root,'src','lib.rs')}}]});
  const observer:FileObserverReceipt={version:1,observedPath:process.execPath,artifactPath:process.execPath,abi:'linux-x86_64-v1',
    sourceSha256:'1'.repeat(64),sha256:createHash('sha256').update(readFileSync(process.execPath)).digest('hex')};
  durableRecord(join(trace,'observer-receipt.json'),observer);
  const start={kind:'start',version:2,mechanism:'seccomp-user-notification',noNewPrivileges:true};
  const complete=(attempts:number)=>({kind:'complete',complete:true,root:ROOT_PID,entered:true,execErrno:0,exit:0,signal:0,attempts,errors:0,drainComplete:true,observerSignal:0});
  const opens=(files:string[])=>files.map((file,i)=>({kind:'attempt',id:String(i+1),tid:ROOT_PID,tgid:ROOT_PID,ppid:0,birth:'1',parentBirth:'0',
    syscall:'openat',operation:'open',outcome:'unknown',canceled:false,factsComplete:true,args:['ffffffffffffff9c','0','0','0','0','0'],
    cwd:fact(root),image:fact(process.execPath),argvRead:false,argv:fact(''),paths:[{arg:1,dirfdArg:0,value:fact(file)}],dirfds:[{arg:0,fd:-100,target:fact(root)}]}));
  // Cargo's capture: its observer's own entry, reading the crate's source.
  writeFileSync(join(trace,'cargo.raw.gz'),native([start,{kind:'root-start',root:ROOT_PID},...opens(['src/lib.rs']),{kind:'root-exit',root:ROOT_PID,exit:0,signal:0},complete(1)]));
  const attempts=opens(['declared.json','undeclared.json','other.json']);
  const file='binary-0.raw.gz',raw=join(trace,file);
  const bytes=native([start,{kind:'root-start',root:ROOT_PID},...attempts,{kind:'root-exit',root:ROOT_PID,exit:0,signal:0},complete(attempts.length)]);
  writeFileSync(raw,bytes);
  const replay=prepareRustTestExecution({artifacts,root,cwd:root,argv:[executable],env});
  const preparedPath=join(trace,'binary-0.prepared.json');
  durableRecord(preparedPath,options.drift?prepareRustTestExecution({artifacts,root,cwd:root,argv:[executable,'--another-replay'],env}).receipt:replay.receipt);
  const executionPath=join(trace,'binary-0.execution.json');
  durableRecord(executionPath,replay.finish({path:raw,sha256:createHash('sha256').update(bytes).digest('hex'),bytes:bytes.length},options.pid??ROOT_PID));
  const prepared=reference(preparedPath),execution=reference(executionPath);
  durableRecord(join(trace,'executions.json'),{version:1,executions:[{...execution,prepared}]});
  const {target}=readPreparedRustTestExecution(prepared);
  const capture:RustInputCapture={raw,cwd:root,root,observer,target};
  const targets=new Map([[target.source,{target:{...target,unitTests:true,doctests:false},snapshot:snapshot(['declared.json'])}]]);
  const tracked=trackedFrom(['declared.json','undeclared.json','other.json','src/lib.rs'],{present:()=>true,ignored:()=>new Set<string>()});
  /** Take the published capture back, as though its observer had not begun it. */
  const unpublish=()=>{renameSync(raw,raw+'.held');return readFileSync(raw+'.held');};
  return {root,trace,file,raw,bytes,capture,targets,tracked,prepared,execution,unpublish};
}

/** What a follower has read of a capture: each read's file and how far into it. */
function follower(){
  const reads:FollowedRead[]=[];
  return {reads,consumed:(read:FollowedRead)=>{reads.push(read);},
    /** The follower has read `bytes` of the file at `path`. */
    read:(path:string,bytes:number)=>waitFor(`the follower to read ${bytes} bytes of ${path}`,()=>reads.some(read=>read.path===path&&read.bytes>=bytes))};
}
/** Write a capture as its observer does: into its pending file, a part at a
 * time, then published by renaming it to its record, unless `publish` is false.
 * Given its `follower`, each part is written only once the follower has read
 * every earlier one from the pending file. */
async function observe(raw:string,bytes:Buffer,options:{parts?:number;publish?:boolean;follower?:ReturnType<typeof follower>}={}){
  const pending=raw+'.pending.4242',parts=options.parts??4,size=Math.ceil(bytes.length/parts);
  writeFileSync(pending,'');
  for(let at=0;at<bytes.length;at+=size){
    writeFileSync(pending,bytes.subarray(at,at+size),{flag:'a'});
    await options.follower?.read(pending,Math.min(bytes.length,at+size));
  }
  if(options.publish??true)renameSync(pending,raw);
  return pending;
}
function settled<T>(promise:Promise<T>){
  const state={done:false};
  promise.then(()=>{state.done=true;},()=>{state.done=true;});
  return state;
}

test('a capture validated as its observer writes it reports what it reports validated from its file, once its replay\'s receipt arrives',async t=>{
  const run=tracedRun(t,'follow-report');
  const fromFile=join(run.trace,'from-file.validation.jsonl.gz'),followed=join(run.trace,'followed.validation.jsonl.gz');
  await validateRustInputCapture({capture:run.capture,targets:run.targets,output:fromFile,prepared:run.prepared,execution:run.execution});
  const bytes=run.unpublish();
  let close!:(receipt:Receipt|null)=>void;
  const closed=new Promise<Receipt|null>(resolve=>{close=resolve;});
  const reader=follower();
  const validation=validateRustInputCapture({capture:run.capture,targets:run.targets,output:followed,prepared:run.prepared,closed,consumed:reader.consumed});
  const pending=await observe(run.raw,bytes,{follower:reader});
  close(run.execution);
  await validation;
  // Its report names the execution its finished receipt gives: equal bytes are a report that waited for that receipt.
  assert.deepEqual(readFileSync(followed),readFileSync(fromFile),'the report does not depend on when its capture was read');
  assert.ok(reader.reads.filter(read=>read.path===pending).length>=4,'every part was read from the pending file before the next was written');
  await assert.rejects(validateRustInputCapture({capture:run.capture,targets:run.targets,output:join(run.trace,'unbound.gz'),closed:Promise.resolve(run.execution)}),
    /bound to its prepared receipt alone/);
});

test('a followed capture its replay abandoned, or its observer never published, or published as another file, fails',async t=>{
  const run=tracedRun(t,'follow-failures');
  const bytes=run.unpublish();
  // Published, but the replay could not finish its receipt.
  const abandoned=validateRustInputCapture({capture:run.capture,targets:run.targets,output:join(run.trace,'abandoned.gz'),prepared:run.prepared,
    closed:observe(run.raw,bytes).then(()=>null)});
  await assert.rejects(abandoned,/its replay was abandoned before its receipt/);
  renameSync(run.raw,run.raw+'.again');
  // Its observer ended without publishing what it wrote.
  let close!:(receipt:Receipt|null)=>void;
  const closed=new Promise<Receipt|null>(resolve=>{close=resolve;});
  const unpublished=validateRustInputCapture({capture:run.capture,targets:run.targets,output:join(run.trace,'unpublished.gz'),prepared:run.prepared,closed});
  const pending=await observe(run.raw,bytes.subarray(0,bytes.length-8),{publish:false});
  close(null);
  await assert.rejects(unpublished,/its observer ended without publishing/);
  renameSync(pending,pending+'.dropped');
  // What is published is not the file that was followed: published only once
  // the follower reads from its pending file.
  const reader=follower();
  const replaced=validateRustInputCapture({capture:run.capture,targets:run.targets,output:join(run.trace,'replaced.gz'),prepared:run.prepared,
    closed:new Promise<Receipt|null>(()=>{}),consumed:reader.consumed});
  await observe(run.raw,bytes.subarray(0,bytes.length-8),{publish:false,follower:reader});
  writeFileSync(run.raw+'.other',bytes);renameSync(run.raw+'.other',run.raw);
  await assert.rejects(replaced,/the published record is not the file followed/);
});

test('a finished receipt that is not its prepared receipt\'s replay, or names another root than its capture, is refused',async t=>{
  const drift=tracedRun(t,'follow-drift',{drift:true});
  assert.throws(()=>traceCaptures(drift.root,drift.trace),/replay receipt differs from its prepared receipt/,'the manifest binds each receipt to its replay');
  await assert.rejects(validateRustInputCapture({capture:drift.capture,targets:drift.targets,output:join(drift.trace,'drift.gz'),prepared:drift.prepared,execution:drift.execution}),
    /replay receipt differs from its prepared receipt/);
  await assert.rejects(validateRustInputCapture({capture:drift.capture,targets:drift.targets,output:join(drift.trace,'drift-followed.gz'),prepared:drift.prepared,
    closed:Promise.resolve(drift.execution)}),/replay receipt differs from its prepared receipt/,'nor when its capture is followed');
  const pid=tracedRun(t,'follow-pid',{pid:ROOT_PID+1});
  for(const [name,bound] of [['from-file',{execution:pid.execution}],['followed',{closed:Promise.resolve(pid.execution)}]] as const)
    await assert.rejects(validateRustInputCapture({capture:pid.capture,targets:pid.targets,output:join(pid.trace,name+'.gz'),prepared:pid.prepared,...bound}),
      /replay receipt differs from its raw capture/,name);
});

test('coverage is the same whether a capture was followed beside the tests, waited for room, or was never announced',async t=>{
  const unbounded:CapturePool={width:2,memoryBytes:Number.POSITIVE_INFINITY};
  // One run for every arm, so each report names the same raw; each arm writes its own reports.
  const run=tracedRun(t,'follow-coverage');
  /** One arm's coverage: its result, candidates and reports. */
  const coverage=async(arm:string,session?:ReturnType<typeof captureSession>)=>{
    const reports=join(run.trace,'reports-'+arm.replaceAll(' ','-'));
    const result=await coverageOfCaptures({root:run.root,captures:traceCaptures(run.root,run.trace),reports,targets:run.targets,tracked:run.tracked,reach,
      pool:unbounded,...(session?{session}:{})});
    return {arm,result:JSON.stringify(result),candidates:readFileSync(join(reports,'candidates.json'),'utf8'),
      reports:['cargo','binary-0'].map(name=>readFileSync(join(reports,name+'.validation.jsonl.gz')))};
  };
  const follow=(arm:string):CaptureJob=>({...captureJob(join(run.trace,'reports-'+arm.replaceAll(' ','-')),run.targets,{file:run.file,capture:run.capture,prepared:run.prepared}),follow:true});
  const arms=[await coverage('from its file')];
  {
    // tests.mjs without its channel announces nothing: every capture is validated after the tests.
    const session=captureSession({pool:unbounded,cost:captureJobCost(new Map()),beside:true});
    t.after(()=>session.close());
    session.testsEnded();
    arms.push(await coverage('never announced',session));
    await session.close();
  }
  {
    const arm='followed beside the tests',bytes=run.unpublish();
    const session=captureSession({pool:unbounded,cost:captureJobCost(new Map()),beside:true});
    t.after(()=>session.close());
    const early=session.add(follow(arm));
    await observe(run.raw,bytes);
    session.closed(run.file,run.execution);
    await early;
    session.testsEnded();
    arms.push(await coverage(arm,session));
    assert.equal(session.added(run.file)?.result,early,'the followed validation is the one taken');
    await session.close();
  }
  {
    // What the step holds sits at its forecast: the followed capture waits,
    // never starts beside the tests, and is validated once, from its file, after them.
    const arm='waited for room',bytes=run.unpublish();
    let looked=0,lookedAgain!:()=>void;
    const again=new Promise<void>(resolve=>{lookedAgain=resolve;});
    const charge=()=>{if(++looked===2)lookedAgain();return 100;};
    const session=captureSession({pool:{width:2,memoryBytes:100,charge},cost:()=>1,beside:true});
    t.after(()=>session.close());
    const early=session.add(follow(arm));
    const state=settled(early);
    await observe(run.raw,bytes);
    session.closed(run.file,run.execution);
    // The session reads the charge only to look for room: a second reading is its retry.
    await again;
    assert.equal(state.done,false,'no room beside the tests: the capture waited');
    session.testsEnded();
    await assert.rejects(early,/not started beside the tests/);
    arms.push(await coverage(arm,session));
    assert.notEqual(session.added(run.file)?.result,early,'validated from its file instead');
    await session.close();
  }
  const [reference,...others]=arms;
  for(const arm of others){
    assert.equal(arm.result,reference!.result,arm.arm);
    assert.equal(arm.candidates,reference!.candidates,arm.arm);
    assert.deepEqual(arm.reports,reference!.reports,arm.arm);
  }
  // Every arm compares the binary's three reported subjects, not an empty report.
  const decided=JSON.parse(reference!.result) as {captures:{file:string;counts:{reportedSubjects:number}}[]};
  assert.equal(decided.captures.find(row=>row.file===run.file)?.counts.reportedSubjects,3);
});

test('a followed capture its replay abandoned is validated again from its file; a disk-full failure of its follow is the step\'s, never retried',async t=>{
  const pool=standIns();t.after(()=>pool.stop());
  const reports=testScratch(t,'follow-disk-full'),file='binary-0.raw.gz',target={package:'fixture',source:'src/lib.rs',name:'unit',kind:['test']};
  const tracked=trackedFrom([],{present:()=>false,ignored:()=>new Set()}),targets=new Map();
  const execution={path:'/trace/binary-0.execution.json',sha256:'e'.repeat(64),bytes:1};
  /** One run whose capture is followed beside the tests with `raw`, closed with `closed`, then decided. */
  const arm=async(raw:string,closed:typeof execution|null)=>{
    const capture={...followedJob(file).capture,raw,target};
    const session=captureSession({pool:{width:1,memoryBytes:Number.POSITIVE_INFINITY},cost:()=>1,create:pool.create,beside:true});
    t.after(()=>session.close());
    const dispatched=pool.dispatched.length;
    const early=session.add({...captureJob(reports,targets,{file,capture}),follow:true});
    session.closed(file,closed);
    await assert.rejects(early);
    session.testsEnded();
    const outcome=await coverageOfCaptures({root:'/',captures:[{file,capture,execution}],reports,targets,tracked,reach:()=>[],session})
      .then(result=>({result}),(error:unknown)=>({error:error as Error&{code?:string}}));
    await session.close();
    return {outcome,dispatched:pool.dispatched.slice(dispatched)};
  };
  // Abandoned: validated again, from its file, which the manifest vouches
  // for. Stand-ins write no report, so only the decision then fails, reading it.
  const abandoned=await arm('',null);
  assert.ok('error' in abandoned.outcome);
  assert.equal(abandoned.outcome.error.code,'ENOENT',abandoned.outcome.error.message);
  assert.deepEqual(abandoned.dispatched,[file,file],'validated beside the tests, then again from its file');
  // Its report could not be written while followed, though from its file it
  // could be once the tests' scratch is gone: the step's disk was full, and
  // that is its verdict.
  const full=await arm('error-followed',execution);
  assert.ok('error' in full.outcome);
  assert.match(String(full.outcome.error.message),/rust-inputs coverage of binary-0\.raw\.gz: unreadable raw/);
  assert.equal(full.outcome.error.code,'ENOSPC');
  assert.deepEqual(full.dispatched,[file],'never validated again');
});
