// Test execution and completion protocol, independent of scope launchers.
import {run} from 'node:test';
import {spec} from 'node:test/reporters';
import {finished} from 'node:stream/promises';
import {resolve,relative} from 'node:path';
import {fileURLToPath} from 'node:url';
import {hostObservations} from './host-observations.ts';
import {publishHung,publishToolingFailure,PressureError,ToolingInstrumentError,type InstrumentResult} from './step-result.ts';
import {CommandLiveness} from './command-liveness.ts';
import {HostStateError} from './host-state.ts';
import {AssertionError} from 'node:assert';
import {ToolingEntryActivity,type ToolingActivitySample} from './tooling-entry-activity.ts';

export const TOOLING_IDLE_GUARD_MS=5*60_000;
/** Cancellation/abortion is unfinished work; only completed test or hook errors
 * supply definite failures, including reports delivered after a guard fires. */
export function completedTestFailure(data:{details:{passed?:boolean;error?:unknown};todo?:unknown;skip?:unknown}):boolean {
  const error=data.details.error;
  const failureType=typeof error==="object"&&error!==null&&"failureType" in error&&typeof error.failureType==="string"?error.failureType:"";
  return data.details.passed===false&&!data.todo&&!data.skip&&!["testAborted","cancelledByParent","subtestsFailed","testTimeoutFailure"].includes(failureType);
}
/** The host-state fault a completed failed test ended with: the value its
 * body or one of its hooks (a cleanup's t.after, say) threw, or the `actual`
 * of the assertion that rejected it (an
 * assert.rejects or assert.throws pattern), when that is a HostStateError
 * instance (the entry runs in-process, so the instance survives). No deeper:
 * a refusal whose cleanup met the host is still a refusal. Any other error,
 * including every other ToolingInstrumentError, is a completed failure. */
export function completedHostFault(data:{details:{error?:unknown}}):HostStateError|undefined {
  const error=data.details.error;
  if(typeof error!=="object"||error===null||!("failureType" in error)||!["testCodeFailure","hookFailed"].includes(error.failureType as string))return;
  const primary=(error as {cause?:unknown}).cause;
  if(primary instanceof HostStateError)return primary;
  if(primary instanceof AssertionError&&primary.actual instanceof HostStateError)return primary.actual;
  return;
}
const timedOut=(data:{details:{error?:unknown}})=>{
  const error=data.details.error;
  return typeof error==="object"&&error!==null&&"failureType" in error&&error.failureType==="testTimeoutFailure";
};
/** One test file of a run: when it started after the run began and how long it ran, null where it never did, and whether it passed. */
export type ToolingFileTime={file:string;startedMs:number|null;wallMs:number|null;passed:boolean|null};
/** A run's own times: its wall, how many files it runs at once, and each file's. */
export type ToolingTimes={version:1;wallMs:number;concurrency:number;files:ToolingFileTime[]};
export type ToolingResult={status:0|1|2;completedFailures:number;times?:ToolingTimes;
  observationFailure?:{kind:ToolingInstrumentError['kind'];reason:string}};
function readToolingTimes(value:unknown):ToolingTimes {
  const times=value as ToolingTimes,span=(n:unknown)=>n===null||typeof n==="number"&&Number.isFinite(n)&&n>=0;
  if(typeof value!=="object"||value===null||times.version!==1||typeof times.wallMs!=="number"||!span(times.wallMs)
      ||!Number.isSafeInteger(times.concurrency)||times.concurrency<1||!Array.isArray(times.files)
      ||times.files.some(row=>typeof row!=="object"||row===null||typeof row.file!=="string"||!span(row.startedMs)||!span(row.wallMs)||!(row.passed===null||typeof row.passed==="boolean")))
    throw new ToolingInstrumentError("tooling-setup","invalid tooling worker file times");
  return times;
}
/** A worker report is private to one invocation. Missing or malformed evidence
 * never becomes a successful run or an inferred failure count. */
export function readToolingCompletion(value:unknown,nonce:string,status:number):ToolingResult {
  if(typeof value!=="object"||value===null)throw new ToolingInstrumentError("tooling-setup","invalid tooling worker completion");
  const report=value as Record<string,unknown>;
  if(report.version!==2||report.nonce!==nonce||![0,1,2].includes(report.status as number)||report.status!==status
      ||typeof report.completedFailures!=="number"||!Number.isSafeInteger(report.completedFailures)||report.completedFailures<0
      ||(report.completedFailures>0&&status!==1))throw new ToolingInstrumentError("tooling-setup","tooling worker completion disagrees with its process status or completed-failure evidence");
  let observationFailure:ToolingResult['observationFailure'];
  if(report.observationFailure!==undefined){
    const value=report.observationFailure as NonNullable<ToolingResult['observationFailure']>;
    if(typeof value!=='object'||value===null||!['tooling-setup','tooling-cleanup','user-manager'].includes(value.kind)||typeof value.reason!=='string'||!value.reason
        ||report.status!==1||report.completedFailures===0)throw new ToolingInstrumentError('tooling-setup','invalid tooling observation failure beside completed results');
    observationFailure={kind:value.kind,reason:value.reason};
  }
  return {status:report.status as ToolingResult["status"],completedFailures:report.completedFailures,...(report.times===undefined?{}:{times:readToolingTimes(report.times)}),
    ...(observationFailure?{observationFailure}:{})};
}

/**
 * What a run's file times say: its wall beside its files' walls; its critical
 * path, the file that ended last; when its slots were last all busy, after
 * which the files still running set the wall alone; and every file by wall.
 */
export function toolingTimesReport(times:ToolingTimes,root?:string):string[] {
  const seconds=(ms:number)=>(ms/1000).toFixed(1)+" s",name=(file:string)=>root?relative(root,file):file;
  const done=times.files.filter((row):row is ToolingFileTime&{startedMs:number;wallMs:number}=>row.startedMs!==null&&row.wallMs!==null);
  const total=done.reduce((sum,row)=>sum+row.wallMs,0),end=(row:{startedMs:number;wallMs:number})=>row.startedMs+row.wallMs;
  const lines=[`tooling files: ${times.files.length} in ${seconds(times.wallMs)}; their walls sum to ${seconds(total)}, ${(total/Math.max(times.wallMs,1)).toFixed(1)} running at once on average, of ${times.concurrency} at most`];
  const last=done.reduce<typeof done[number]|undefined>((late,row)=>!late||end(row)>end(late)?row:late,undefined);
  if(last)lines.push(`tooling critical path: ${name(last.file)}, from ${seconds(last.startedMs)} for ${seconds(last.wallMs)}`);
  let running=0,full:number|null=null;
  for(const [at,step] of done.flatMap(row=>[[row.startedMs,1],[end(row),-1]] as const).sort((a,b)=>a[0]-b[0]||a[1]-b[1])){running+=step;if(running>=times.concurrency)full=at;}
  lines.push(full===null?`tooling slots: never all ${times.concurrency} busy`
    :`tooling slots: all ${times.concurrency} last busy at ${seconds(full)}; ${done.filter(row=>end(row)>full!).length} file(s) ran on after it`);
  for(const row of [...done].sort((a,b)=>b.wallMs-a.wallMs))lines.push(`tooling file ${seconds(row.wallMs).padStart(9)} from ${seconds(row.startedMs).padStart(8)}  ${name(row.file)}${row.passed?"":" (failed)"}`);
  for(const row of times.files.filter(row=>row.startedMs===null||row.wallMs===null))lines.push(`tooling file  unfinished  ${name(row.file)}`);
  return lines;
}
export const TOOLING_SELF_TEST_FILE=fileURLToPath(new URL('./owed.mjs',import.meta.url));
export type ToolingRequest={files:string[];idleMs?:number;execArgv?:string[];complete:string;nonce:string;selectorSelfTest?:'include'|'only';singleProcess?:true};
export function toolingEntryFiles(request:ToolingRequest):string[]{
  const files=request.files.map(file=>resolve(file));
  return request.selectorSelfTest==='include'&&!files.includes(TOOLING_SELF_TEST_FILE)?[...files,TOOLING_SELF_TEST_FILE]:files;
}
export function readToolingRequest(value:unknown):ToolingRequest {
  if(typeof value!=="object"||value===null)throw new ToolingInstrumentError("tooling-setup","invalid tooling worker request");
  const row=value as Record<string,unknown>;
  const strings=(list:unknown):list is string[]=>Array.isArray(list)&&list.every(item=>typeof item==="string"&&item.length>0);
  if(!strings(row.files)||!row.files.length||typeof row.complete!=="string"||!row.complete||typeof row.nonce!=="string"||!row.nonce
      ||(row.execArgv!==undefined&&!strings(row.execArgv))
      ||(row.selectorSelfTest!==undefined&&row.selectorSelfTest!=='include'&&row.selectorSelfTest!=='only')
      ||(row.singleProcess!==undefined&&(row.singleProcess!==true||row.files.length!==1||row.selectorSelfTest!==undefined))
      ||(row.selectorSelfTest==='only'&&(row.files.length!==1||resolve(row.files[0]!)!==TOOLING_SELF_TEST_FILE))
      ||(row.idleMs!==undefined&&(typeof row.idleMs!=="number"||!Number.isSafeInteger(row.idleMs)||row.idleMs<=0)))
    throw new ToolingInstrumentError("tooling-setup","invalid tooling worker request fields");
  return {files:row.files,complete:row.complete,nonce:row.nonce,...(row.singleProcess===true?{singleProcess:true}:{}),...(row.selectorSelfTest===undefined?{}:{selectorSelfTest:row.selectorSelfTest as 'include'|'only'}),...(row.idleMs===undefined?{}:{idleMs:row.idleMs as number}),...(row.execArgv===undefined?{}:{execArgv:row.execArgv as string[]})};
}

/** The enclosing scope is already a fresh process for exactly this file.
 * Its surviving controller owns activity and termination; this process owns
 * Node's completed-test evidence and serializes it before another body runs. */
export async function runToolingEntry(file:string,progress:(event:'start'|'complete',id:number,name:string,failed?:boolean)=>void):Promise<ToolingResult>{
  const owners=new ToolingTestOwners([file]);
  let completedFailures=0,success=true,summarized=false,instrument:HostStateError|undefined,unfinished=false;
  const stream=run({files:[file],isolation:'none',setup:events=>{
    events.on('test:enqueue',data=>{owners.file(data);});
    events.on('test:dequeue',data=>{owners.file(data);progress('start',data.testId,data.name);});
    events.on('test:complete',data=>{
      owners.file(data);
      const definite=completedTestFailure(data),held=definite?completedHostFault(data):undefined;
      // One kind holds the file as that kind; host faults of different kinds
      // (an unanswered manager beside a cgroup that never realized) are a
      // person's to judge, tooling-setup, never a retry.
      if(held)instrument=!instrument?new HostStateError(held.kind,`${data.name}: ${held.message}`,{cause:held})
        :instrument.kind===held.kind?instrument
        :new HostStateError('tooling-setup',`${instrument.message}; ${data.name}: ${held.message}`,{cause:new AggregateError([instrument,held])});
      if(timedOut(data))unfinished=true;
      const failed=definite&&!held;if(failed)completedFailures++;
      progress('complete',data.testId,data.name,failed);
    });
    events.on('test:summary',data=>{summarized=true;if(!data.success)success=false;});
  }});
  const report=stream.compose(spec);report.pipe(process.stdout,{end:false});await finished(report);
  if(!summarized)throw new ToolingInstrumentError('tooling-setup','tooling entry ended without a test summary');
  // Fixture teardown may revoke its environment before Node ends this stream.
  // The outside controller owns final timing as well as activity sampling.
  const exited=process.exitCode!==undefined&&Number(process.exitCode)!==0;
  if(exited)success=false;
  // The host fault alone holds the file. Anything else that failed it -- a
  // completed failure, a timeout, a nonzero exit -- keeps the file FAIL.
  if(instrument&&!completedFailures&&!unfinished&&!exited)throw instrument;
  if(!success&&!completedFailures){
    // The isolated API's file wrapper used to report a nonzero process exit
    // even when all assertions passed. Keep that definite file failure.
    progress('complete',Number.MAX_SAFE_INTEGER,file,true);completedFailures++;
  }
  if(instrument){
    process.stderr.write(`${instrument.name}: ${instrument.message}\n`);
    return {status:1,completedFailures,observationFailure:{kind:instrument.kind,reason:instrument.message}};
  }
  return {status:success?0:1,completedFailures};
}

type TestActivity={entryFile?:string;file?:string;name?:string;testId?:number;parentId?:number};
/** Node test IDs are local to an entry's worker. entryFile namespaces them;
 * source file locations alone never assign an imported helper's ownership. */
export class ToolingTestOwners {
  private readonly roots:Set<string>;
  private readonly tests=new Map<string,Set<number>>();
  constructor(files:Iterable<string>){this.roots=new Set([...files].map(file=>resolve(file)));}
  file(data:TestActivity):string|undefined {
    if(data.entryFile!==undefined){
      const entry=resolve(data.entryFile);
      if(!this.roots.has(entry))throw new ToolingInstrumentError("tooling-setup",`test event names an unowned entry: ${entry}`);
      if(data.testId!==undefined){
        if(!Number.isSafeInteger(data.testId)||data.testId<=0||!Number.isSafeInteger(data.parentId)||typeof data.parentId!=="number"||data.parentId<0)
          throw new ToolingInstrumentError("tooling-setup","invalid test ownership identity");
        const known=this.tests.get(entry)??new Set<number>();
        if(data.parentId!==0&&!known.has(data.parentId))throw new ToolingInstrumentError("tooling-setup",`test parent is missing in ${entry}`);
        known.add(data.testId);this.tests.set(entry,known);
      }
      return entry;
    }
    // The outer file wrapper and file-level stdout/stderr precede worker IDs.
    if(data.file&&this.roots.has(resolve(data.file)))return resolve(data.file);
    if(data.name&&this.roots.has(resolve(data.name)))return resolve(data.name);
    return undefined;
  }
}

export type ToolingTiming={
  scheduleIdle:(callback:()=>void,milliseconds:number,file:string)=>()=>void;
  now:()=>number;
};
export type ToolingActivityLifetime={
  frequency:number;
  watch:(file:string,sample:(value:ToolingActivitySample)=>void,broken:(error:unknown)=>void)=>()=>void;
  sample:()=>void;
  verify:()=>void;
  close:()=>void;
};
export type ToolingActivitySource={
  acquire:(files:ReadonlySet<string>,started:(file:string)=>void,broken:(error:unknown)=>void)=>ToolingActivityLifetime;
};
/** Timing effects and activity acquisition are independent capabilities. A
 * supplied clock retains native acquisition, terminal verification and drain. */
export async function runTooling(files:string[],options:{idleMs?:number;execArgv?:string[];output?:NodeJS.WritableStream;resultEnv?:NodeJS.ProcessEnv;
  timing?:ToolingTiming;activity?:ToolingActivitySource;event?:(name:string,data:TestActivity)=>void}={}):Promise<ToolingResult> {
  const names=new Set(files.map(file=>resolve(file))),controller=new AbortController();
  type Active={live:CommandLiveness;reading?:ToolingActivitySample;cancelIdle?:()=>void;cancelWatch?:()=>void};
  const active=new Map<string,Active>(),owners=new ToolingTestOwners(names);
  if(options.timing!==undefined&&(!options.timing||typeof options.timing.now!=='function'||typeof options.timing.scheduleIdle!=='function'))
    throw new ToolingInstrumentError('tooling-setup','tooling timing capability is incomplete');
  if(options.activity!==undefined&&(!options.activity||typeof options.activity.acquire!=='function'))
    throw new ToolingInstrumentError('tooling-setup','tooling activity acquisition capability is incomplete');
  const timing:ToolingTiming=options.timing??{
    now:hostObservations().now,scheduleIdle:(callback,milliseconds)=>{const timer=setTimeout(callback,milliseconds);return()=>clearTimeout(timer);},
  };
  const source:ToolingActivitySource=options.activity??{acquire:(files,started,broken)=>new ToolingEntryActivity(files,started,broken)};
  let activity:ToolingActivityLifetime|undefined,drained=false,primaryFailure:unknown;
  const errors:unknown[]=[];
  const releaseIdle=(entry:Active)=>{const close=entry.cancelIdle;entry.cancelIdle=undefined;try{close?.();}catch(error){errors.push(error);}};
  const releaseEntry=(entry:Active)=>{
    releaseIdle(entry);const close=entry.cancelWatch;entry.cancelWatch=undefined;try{close?.();}catch(error){errors.push(error);}
  };
  const drain=()=>{
    if(drained)return;drained=true;
    for(const entry of active.values())releaseEntry(entry);
    active.clear();
    try{if(typeof activity?.close==='function')activity.close();}catch(error){errors.push(error);}
    if(errors.length)throw new ToolingInstrumentError('tooling-cleanup','cannot close tooling activity lifetime: '+errors.map(String).join('; '),{cause:new AggregateError(errors)});
  };
  try{
  const schedule=timing.scheduleIdle;
  let hung:string|undefined,hungFile:string|undefined,success=true,priorFailures=0,instrumentError:ToolingInstrumentError|undefined;
  // Each file's tests that have started and not completed: what a hang names,
  // since a hung test prints nothing of its own.
  const open=new Map<string,Map<number|string,string>>();
  const hangReason=()=>{
    const tests=[...(hungFile?open.get(hungFile)?.values()??[]:[])];
    return `tooling file NOT RUN (hung): ${hungFile}; ${hung}${tests.length?` in ${tests.map(name=>JSON.stringify(name)).join(", ")}`:""}; ${priorFailures} prior assertion failure(s) retained in the transcript`;
  };
  const broken=(error:unknown)=>{
    if(instrumentError)return;
    instrumentError=new ToolingInstrumentError('tooling-setup',`cannot observe tooling file activity: ${String(error)}`);
    controller.abort(instrumentError);
  };
  const sample=(file:string,entry:Active,reading:ToolingActivitySample)=>{
    if(hung||instrumentError||!active.has(file))return;
    try{
      entry.reading=reading;const previous=entry.live.cpu;
      const decision=entry.live.sample({now:timing.now(),...reading});
      if(decision){
        if(decision.kind!=='hung')throw Error('tooling inactivity observer received an undelegated budget decision');
        hungFile=file;hung=decision.reason;
        publishHung(hangReason(),options.resultEnv,priorFailures);
        process.stderr.write(hangReason()+'\n');controller.abort(new Error(hangReason()));
      }else if(previous!==entry.live.cpu||reading.busy)arm(file,entry);
    }catch(error){broken(error);}
  };
  const arm=(file:string,entry:Active)=>{
    releaseIdle(entry);
    entry.cancelIdle=schedule(()=>{
      try{
        activity!.sample();
        if(entry.reading===undefined)throw Error(`missing tooling spawn/activity observation at its idle bound: ${file}`);
        sample(file,entry,entry.reading);if(!hung&&!instrumentError)arm(file,entry);
      }
      catch(error){broken(error);}
    },options.idleMs??TOOLING_IDLE_GUARD_MS,file);
  };
  const touch=(file:string)=>{
    let entry=active.get(file);
    if(!entry){
      entry={live:new CommandLiveness(file,{idleMs:options.idleMs??TOOLING_IDLE_GUARD_MS,budgetOwner:'enclosing-step'},timing.now(),activity!.frequency)};
      active.set(file,entry);const owned=entry;
      entry.cancelWatch=activity!.watch(file,reading=>sample(file,owned,reading),broken);
    }
    entry.live.output(timing.now());arm(file,entry);
  };
  const fileOf=(data:TestActivity)=>owners.file(data);
  // Each file's own wrapper test marks its process's start and end.
  const clock=timing.now,begun=clock();
  const times=new Map<string,ToolingFileTime>([...names].map(file=>[file,{file,startedMs:null,wallMs:null,passed:null}]));
  activity=source.acquire(names,file=>touch(file),error=>broken(error));
  if(!activity||typeof activity.watch!=='function'||typeof activity.sample!=='function'||typeof activity.verify!=='function'||typeof activity.close!=='function'
      ||!Number.isFinite(activity.frequency)||activity.frequency<=0)
    throw new ToolingInstrumentError('tooling-setup','tooling activity lifetime capability is incomplete');
  const stream=run({files:[...names],execArgv:options.execArgv,concurrency:true,signal:controller.signal,setup:events=>{
    events.on("test:enqueue",data=>{fileOf(data);});
    events.on("test:dequeue",data=>{
      const file=fileOf(data);if(!file)return;
      touch(file);
      if(data.name&&resolve(data.name)===file)times.get(file)!.startedMs=clock()-begun;
      else if(data.name)open.set(file,(open.get(file)??new Map()).set(data.testId??data.name,data.name));
    });
    for(const event of ["test:stdout","test:stderr","test:start","test:pass","test:fail","test:diagnostic"] as const){
      events.on(event,(data:any)=>{const file=fileOf(data);if(file&&active.has(file))touch(file);});
    }
    events.on("test:complete",data=>{
      // A helper-defined subtest reports its definition's source location, not
      // its owning entry file. All events here belong to this owned stream.
      if(completedTestFailure(data))priorFailures++;
      const file=fileOf(data);if(!file)return;
      open.get(file)?.delete(data.testId??data.name!);
      if(resolve(data.name)===file){
        const entry=active.get(file);if(entry)releaseEntry(entry);active.delete(file);
        const row=times.get(file)!;if(row.startedMs!==null){row.wallMs=clock()-begun-row.startedMs;row.passed=data.details.passed!==false;}
      }
      else if(active.has(file))touch(file);
    });
    events.on("test:summary",data=>{if(!data.success)success=false;});
    if(options.event)for(const event of ["test:enqueue","test:dequeue","test:start","test:complete","test:pass","test:fail"] as const)
      events.on(event,data=>options.event!(event,data));
  }});
  const report=stream.compose(spec);
  report.pipe(options.output??process.stdout,{end:false});
  try{await finished(report);}catch(error){if(!hung&&!instrumentError)throw error;}
  if(!instrumentError&&!hung)try{activity?.verify();}
  catch(error){instrumentError=error instanceof ToolingInstrumentError?error:new ToolingInstrumentError('tooling-setup',String(error));}
  // Drain before deciding the result so a completed assertion remains FAIL
  // beside an observation cleanup error, just as it does beside verification.
  try{drain();}catch(error){
    const cleanup=error as ToolingInstrumentError;
    instrumentError=instrumentError?new ToolingInstrumentError(cleanup.kind,instrumentError.message+'; '+cleanup.message,{cause:new AggregateError([instrumentError,cleanup])}):cleanup;
  }
  // node:test runs this many files at once when concurrency is true.
  const measured:ToolingTimes={version:1,wallMs:clock()-begun,concurrency:Math.max(hostObservations().availableWidth()-1,1),files:[...times.values()]};
  if(instrumentError){
    if(!priorFailures){publishToolingFailure(instrumentError,options.resultEnv);throw instrumentError;}
    // A definite assertion result survives an incomplete observer. The named
    // diagnostic remains separate; no INSTRUMENT frame replaces that FAIL.
    process.stderr.write(`${instrumentError.name}: ${instrumentError.message}\n`);
    if(hung)publishHung(hangReason(),options.resultEnv,priorFailures);
    return {status:1,completedFailures:priorFailures,times:measured,
      observationFailure:{kind:instrumentError.kind,reason:instrumentError.message}};
  }
  if(hung){
    // Draining can deliver a completed failure after the guard's observation.
    // Publish the final evidence only after those events have been consumed.
    publishHung(hangReason(),options.resultEnv,priorFailures);
    return {status:priorFailures>0?1:2,completedFailures:priorFailures,times:measured};
  }
  return {status:success?0:1,completedFailures:priorFailures,times:measured};
  }catch(error){primaryFailure=error;throw error;}
  finally{try{drain();}catch(cleanup){
    if(primaryFailure!==undefined)throw new ToolingInstrumentError('tooling-cleanup',String(primaryFailure)+'; '+String(cleanup),{cause:new AggregateError([primaryFailure,cleanup])});
    throw cleanup;
  }}
}


export type ToolingEntryReply={path:string;bucket:string;result?:ToolingResult;instrument?:InstrumentResult;why?:string};

/** Completed assertions survive unfinished neighbours and observation errors.
 * A file held only because the user manager did not answer (instrument kind
 * user-manager, raised as a UserManagerError by its owner) leaves the step a
 * user-manager instrument when nothing else went wrong; beside any other
 * problem it is tooling-setup, and beside a completed failure the step FAILs. */
export function toolingFileResults(files:readonly string[],replies:readonly ToolingEntryReply[],times:ToolingTimes,
  resultEnv:NodeJS.ProcessEnv={},poolFailure?:unknown):ToolingResult {
  const expected=new Set(files),seen=new Set<string>(),problems:string[]=[],hung:string[]=[],manager:string[]=[];
  let failed=false,completedFailures=0;
  let pressure:PressureError|undefined;
  for(const row of replies){
    if(!expected.has(row.path)||seen.has(row.path)){problems.push('duplicate or unowned tooling file result: '+row.path);continue;}
    seen.add(row.path);
    if(row.instrument?.kind==='memory-pressure')pressure??=new PressureError(row.instrument.reason);
    if(row.bucket!=='tooling'||!row.result){
      if(row.instrument?.kind==='user-manager')manager.push(row.path+': '+row.instrument.reason);
      else problems.push(row.path+': '+(row.why??row.bucket));
      continue;
    }
    let result:ToolingResult;
    try{result=readToolingCompletion({version:2,nonce:'file',...row.result},'file',row.result.status);}
    catch(error){problems.push(row.path+': '+String(error));continue;}
    failed||=result.status===1;completedFailures+=result.completedFailures;
    if(result.observationFailure)problems.push(row.path+': '+result.observationFailure.reason);
    if(row.instrument?.kind==='hung'||result.status===2)hung.push(row.instrument?.reason??row.path+': tooling file did not finish');
    else if(row.instrument)problems.push(row.path+': '+row.instrument.reason);
  }
  for(const file of files)if(!seen.has(file))problems.push('missing tooling file result: '+file);
  if(poolFailure!==undefined){
    if(poolFailure instanceof ToolingInstrumentError&&poolFailure.kind==='user-manager')manager.push(poolFailure.message);
    else problems.push(String(poolFailure));
  }
  if(hung.length)publishHung(hung.join('\n'),resultEnv,completedFailures);
  if(manager.length&&!problems.length&&!completedFailures&&!hung.length)
    throw new ToolingInstrumentError('user-manager','the user manager did not answer:\n'+manager.join('\n'));
  problems.push(...manager);
  if(problems.length){
    const reason=problems.join('\n');
    if(!completedFailures){if(poolFailure instanceof PressureError)throw poolFailure;if(pressure)throw pressure;throw new ToolingInstrumentError('tooling-setup',reason);}
    process.stderr.write('tooling observation failures beside completed assertions:\n'+reason+'\n');
    return {status:1,completedFailures,times,observationFailure:{kind:'tooling-setup',reason}};
  }
  return {status:failed?1:hung.length?2:0,completedFailures,times};
}

