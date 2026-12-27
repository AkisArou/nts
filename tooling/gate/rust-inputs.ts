// The `rust-inputs` gate step (#761): the workspace's Rust tests run once
// under the file observer, through the same tests.mjs route and test-profile.ts
// build as the `tests` step, and every tracked file they opened must be one a
// change to which owes the tests (rust-input-coverage.ts).
//
//   node tooling/gate/rust-inputs.ts          (the gate's `rust-inputs` step)
//
// Selection owes the tests only for what those declarations reach; this step
// is what makes a test that reads a tracked file no change to which would owe
// the tests fail. The observer follows every process a test starts, and
// records directory listings and failed lookups beside opens.
//
// One run sees only the reads of the conditions it ran under: a read taken
// only under another environment, input or host is unseen until a run takes
// it. So the step runs on every wide run, never once: drift is red at the
// first wide run that makes the read, and the culprit search bisects that red
// to the commit that added it.
//
// The step validates each capture while its binary writes it (#1807): tests.mjs
// announces captures through an IPC channel (rust-input-capture-events.ts), and
// the step's coverage pool follows each one beside the tests, below their CPU
// priority and within the step's forecast. Once the tests end, the captures of
// the run's manifest are taken in their order: one validated beside the tests
// is taken when it is the manifest's own capture and its validation succeeded,
// and any other is validated then, from its file. A capture's report does not
// depend on when it was validated, so neither does the result.
// The capture lives in the step's own temporary, whose disk the runner admits
// before the step's slots and memory and names to it (run.mjs,
// NTS_GATE_STEP_DISK); the step writes only beneath it, and removes it once
// checked. coverage.json in the run directory keeps
// the result.
import {spawn,spawnSync} from 'node:child_process';
import {mkdirSync,mkdtempSync,readFileSync,rmSync,statSync} from 'node:fs';
import {dirname,join} from 'node:path';
import {deserialize,serialize} from 'node:v8';
import {Worker} from 'node:worker_threads';
import {fileURLToPath} from 'node:url';
import {runAsCommand,exitCommand,isCommandExit,registerCommandCloser} from '../differential/command-entry/main.ts';
import {ENVIRONMENT_CONTEXT} from '../differential/oracle-seal/main.ts';
import type {Context} from './environment-types.ts';
import {durableRecord} from './durable-record.ts';
import {DIAGNOSTIC_ONLY_PREFIX,ToolingInstrumentError,diskFull,publishStepInstrument,publishToolingFailure} from './step-result.ts';
import {captureJob,captureJobCost,coverageOfCaptures,traceCapture,traceCaptures,traceObserver,trackedPaths,describeCoverage,validateCoverageCaptures,type CoverageCapture,type ValidatedCapture} from './rust-input-coverage.ts';
import {declaredRustInputs} from './rust-input-declarations.ts';
import type {RuntimeTargetInputs} from './rust-input-validation.ts';
import {withoutStepInstrument} from './canonical-environment.ts';
import {infrastructureProbe} from './infrastructure-probe.ts';
import {gitArguments} from './git-arguments/main.ts';
import {readDoctestCalls,readFailedReplayTargets} from './rust-test-inputs.ts';
import {failureIdentityFrame} from './failure-identity.ts';
import {capturePool,captureSession,type CaptureSession} from './rust-input-coverage-pool.ts';
import {captureEvent,type CaptureEvent} from './rust-input-capture-events.ts';
import {captureHistoryFile,captureKey,readCaptureHistory,writeCaptureHistory,type CaptureObservation} from './rust-input-capture-history.ts';
import {readPreparedRustTestExecution} from './rust-test-execution.ts';
import {hostObservations} from './host-observations.ts';
import {PRODUCER_STOP_MS,producer} from './producer-stop.ts';

const TESTS=fileURLToPath(new URL('./tests.mjs',import.meta.url));
const COVERAGE_ONLY='--coverage-after-replay';

const DECLARATIONS=new URL('./rust-input-declarations-worker.ts',import.meta.url);
/** The host's monotonic clock: the phase split it times is reported, never a verdict. */
const clock=hostObservations();

const treeRoot=()=>infrastructureProbe({purpose:'rust-inputs tree',command:'git',args:gitArguments(['rev-parse','--show-toplevel']),cwd:process.cwd()}).stdout.trim();
/** This tree's declared runtime inputs, read beside the tests. */
type Declarations={root:string;targets:Map<string,RuntimeTargetInputs>};
/** What followed the captures beside the tests. */
type Beside={declarations:Declarations;session:CaptureSession};
/**
 * What the step hands its reporter after a red replay, on the reporter's
 * standard input: the declarations read beside the tests, when they were,
 * and the validations of the manifest's captures (validatedBeside).
 */
type Handoff={declarations?:Declarations;validated:ValidatedCapture[]};

/**
 * Validate and decide. Declarations read beside the tests, by the step or
 * handed to its reporter, are this tree's: they are read again only if the
 * tree is not the one they were read from. `validated` are the validations a
 * reporter is handed: each still the manifest's own is taken as it is.
 */
async function measureCoverage(trace:string,reports:string,record:string,
  {declarations,session,validated}:{declarations?:Declarations|undefined;session?:CaptureSession;validated?:readonly ValidatedCapture[]}={}){
  const root=treeRoot();
  const targets=declarations?.root===root?declarations.targets:declaredRustInputs(root),tracked=trackedPaths(root);
  const captures=traceCaptures(root,trace);
  // The step's slots, idle once its tests end, validate the captures at once:
  // in the session that followed them beside the tests, when there was one.
  // Registered after the capture's closer, the pool drains before the capture
  // its workers read and write is removed.
  const historyFile=captureHistoryFile();
  const result=await coverageOfCaptures({root,captures,reports,targets,tracked,pool:capturePool(),register:registerCommandCloser,
    history:readCaptureHistory(historyFile),...(session?{session}:{}),...(validated?{validated}:{})});
  durableRecord(record,{version:1,...result});
  if(session)await recordCaptureHistory(captures,session);
  return {lines:describeCoverage(result),missedPaths:[...new Set(result.missed.map(gap=>gap.path||'.'))].sort()};
}

/** What each capture's validation held, for the next run's pool to expect. */
async function recordCaptureHistory(captures:readonly CoverageCapture[],session:CaptureSession){
  const historyFile=captureHistoryFile();
  if(!historyFile)return;
  const observed:CaptureObservation[]=[];
  for(const {file,capture} of captures){
    const validation=await session.added(file)?.result.catch(()=>undefined);
    if(validation)observed.push({key:captureKey(capture),rawBytes:statSync(capture.raw).size,peakBytes:Math.ceil(validation.peakBytes)});
  }
  const warning=writeCaptureHistory(historyFile,observed);
  if(warning)diagnostic('rust-inputs: capture history unwritten: '+warning);
}

/**
 * After a red replay: validate every capture of the run's manifest in the
 * session that followed them, as a green replay's coverage does, and hand the
 * validations to the reporter, which decides. Nothing here launches a tool
 * or publishes: the tree and its declarations are the ones read beside the
 * tests, and validation only writes reports.
 */
async function validatedBeside(trace:string,reports:string,{declarations:{root,targets},session}:Beside):Promise<ValidatedCapture[]>{
  const captures=traceCaptures(root,trace);
  const validated=await validateCoverageCaptures({captures,reports,targets,session,history:readCaptureHistory(captureHistoryFile())});
  await recordCaptureHistory(captures,session);
  return validated;
}

/**
 * The declared runtime inputs, read in a worker beside the tests, below their
 * CPU priority and without the step's instrument: whether the tests end green
 * or red is not known yet, and after a red replay only the reporter may
 * publish a verdict. A failure here is only a diagnostic; coverage then reads
 * them again after the tests, where a failure is reported as it always was.
 */
function declarationsBeside():Promise<Declarations>{
  const worker=new Worker(DECLARATIONS,{env:withoutStepInstrument(process.env)});
  return new Promise((resolve,reject)=>{
    worker.once('message',(declarations:Declarations)=>resolve(declarations));
    worker.once('error',reject);
    worker.once('exit',code=>reject(Error('the declarations worker exited '+code+' without its answer')));
  });
}

/**
 * Validate the captures tests.mjs announces while it runs. An announcement only
 * starts a validation early: whatever cannot be followed (an announcement this
 * cannot read, a capture outside the trace, a prepared receipt that does not
 * parse) is left to be validated from its file once the tests end, so nothing
 * here can change the result.
 */
function followCaptures(trace:string,reports:string,{root,targets}:Declarations,session:CaptureSession):(event:CaptureEvent)=>void{
  let observer:ReturnType<typeof traceObserver>|undefined;
  return event=>{
    try{
      if(event.kind==='capture-closed'){session.closed(event.file,event.execution);return;}
      observer??=traceObserver(trace);
      if(event.kind==='capture-complete'){
        void session.add(captureJob(reports,targets,{file:event.file,
          capture:traceCapture(root,trace,event.file,observer,{doctestCalls:readDoctestCalls(join(trace,'doctest-calls'))})}));
        return;
      }
      if(dirname(event.prepared.path)!==trace)return;
      const {target}=readPreparedRustTestExecution(event.prepared);
      void session.add({...captureJob(reports,targets,{file:event.file,capture:traceCapture(root,trace,event.file,observer,{target}),
        prepared:event.prepared}),follow:true});
    }
    catch(error){
      if(isCommandExit(error))throw error;
      // Validated from its file once the tests end.
    }
  };
}

/** The step's own charge, at its peak while the tests ran and after. */
function chargePeaks(charge:(()=>number)|undefined){
  const peaks={tests:0,after:0};let phase:'tests'|'after'='tests';
  if(!charge)return {ended(){phase='after';},stop(){return undefined;}};
  const sample=()=>{
    try{peaks[phase]=Math.max(peaks[phase],charge());}
    catch(error){if(isCommandExit(error))throw error;/* a sample is evidence, never a verdict */}
  };
  const timer=setInterval(sample,1000);timer.unref();
  return {ended(){sample();phase='after';},stop(){clearInterval(timer);sample();return peaks;}};
}

/**
 * Run the traced tests, validating their captures beside them once the
 * declarations their validation asks for are read, which is also done beside
 * them. Announcements that arrive before then wait for them.
 */
async function tracedTests(trace:string,reports:string,producers:{joined:boolean}){
  const child=spawn(process.execPath,[TESTS],{stdio:['inherit','inherit','inherit','ipc']});
  // tests.mjs and its file observers write the trace: a signal or failure of
  // this command is passed to them, and the trace is removed only once they
  // have drained (the capture's closer is registered before this one). Its
  // own replays have their bound to drain in, and it has as long again for
  // its own end; past that it is killed and the drain fails naming it.
  const traced=producer(child,'rust-inputs traced tests');
  let stopped=false;
  const unregister=registerCommandCloser('rust-inputs traced tests',{
    cancel:reason=>{stopped=true;traced.stop(reason.kind==='signal'?reason.signal:'SIGTERM');},
    // Until tests.mjs is joined, its observers may still write the trace: the capture is kept.
    close:async()=>{producers.joined=false;await traced.joined(2*PRODUCER_STOP_MS);producers.joined=true;},
  });
  const events:CaptureEvent[]=[];
  let deliver:((event:CaptureEvent)=>void)|undefined;
  child.on('message',(message:unknown)=>{
    const event=captureEvent(message);
    if(event)deliver?deliver(event):events.push(event);
  });
  const ended=new Promise<{status:number|null;signal:NodeJS.Signals|null;error?:Error}>(resolve=>{
    child.once('error',error=>resolve({status:null,signal:null,error}));
    child.once('close',(status,signal)=>resolve({status,signal}));
  });
  let beside:Beside|undefined,charge:(()=>number)|undefined;
  try{
    const declarations=await declarationsBeside(),pool=capturePool();
    // Registered after the capture's closer, the session drains before the
    // capture its workers follow is removed.
    // A followed capture's cost is what its last validations held: its start
    // check does not run again as it grows (rust-input-capture-history.ts).
    // Its workers hold no step instrument either: after a red replay, they
    // validate what the reporter decides from (validatedBeside).
    const session=captureSession({pool,cost:captureJobCost(readCaptureHistory(captureHistoryFile())),register:registerCommandCloser,beside:true,
      env:withoutStepInstrument(process.env)});
    beside={declarations,session};charge=pool.charge;
    deliver=followCaptures(trace,reports,declarations,session);
    for(const event of events.splice(0))deliver(event);
  }
  catch(error){
    if(isCommandExit(error))throw error;
    diagnostic('rust-inputs: nothing is validated beside the tests: '+String(error));
    deliver=()=>{};events.length=0;
  }
  const peaks=chargePeaks(charge);
  const tests=await ended;
  // Stopped: the command's drain removes the trace and ends the process, so
  // nothing here reads it on.
  if(stopped)await new Promise<never>(()=>{});
  unregister();
  deliver=()=>{};
  peaks.ended();
  // Whatever the session has not heard of, or could not follow, is validated from its file now.
  beside?.session.testsEnded();
  return {tests,beside,peaks,endedAt:clock.now()};
}

function measureCoverageAfterRed(trace:string,reports:string,record:string,handoff:Handoff):Awaited<ReturnType<typeof measureCoverage>>{
  // Coverage and every tool it launches can report its own errors. Only this
  // reporter can publish a verdict once the replay has completed red. The
  // child is handed the declarations and validations the step holds, on its
  // standard input: it reads their reports and decides.
  const env=withoutStepInstrument(process.env);
  const coverage=spawnSync(process.execPath,[fileURLToPath(import.meta.url),COVERAGE_ONLY,trace,reports,record],
    {env,encoding:'utf8',maxBuffer:16*1024*1024,input:serialize(handoff)});
  if(coverage.error)throw coverage.error;
  if(coverage.status!==0)throw Error(coverage.stderr.trim()||`coverage worker exited ${coverage.signal??coverage.status}`);
  if(coverage.stderr)diagnostic(coverage.stderr.trimEnd());
  return JSON.parse(coverage.stdout);
}

function diagnostic(text:string):void{
  console.error(text.split('\n').map(line=>DIAGNOSTIC_ONLY_PREFIX+line).join('\n'));
}

runAsCommand(import.meta.url,async()=>{
  if(process.argv[2]===COVERAGE_ONLY){
    const [, , ,trace,reports,record]=process.argv;
    if(!trace||!reports||!record)throw Error('rust-inputs coverage worker needs its trace, reports and record paths');
    const {declarations,validated}=deserialize(readFileSync(0)) as Handoff;
    console.log(JSON.stringify(await measureCoverage(trace,reports,record,{declarations,validated})));
    return;
  }
  const run=process.env.NTS_GATE_RUN_DIR,raw=process.env[ENVIRONMENT_CONTEXT];
  if(!run||!raw)throw new ToolingInstrumentError('tooling-setup','rust-inputs runs inside a gate run (NTS_GATE_RUN_DIR and its environment context)');
  const context=JSON.parse(raw) as Context,capture=join(context.temporary.path,'rust-inputs');
  // The runner's admission, for exactly this temporary: never one of the step's own.
  const handed=process.env.NTS_GATE_STEP_DISK;
  if(!handed)throw new ToolingInstrumentError('tooling-setup','rust-inputs runs with the temporary its runner admits for it (NTS_GATE_STEP_DISK)');
  const admitted=JSON.parse(handed) as {path:string;id:string};
  if(admitted.path!==capture)throw new ToolingInstrumentError('tooling-setup',`rust-inputs: its runner admitted ${admitted.path}, not ${capture}`);
  console.log(`  capture: ${capture}, admitted by its runner`);
  // Removed only once every producer writing it has ended: one tests.mjs did
  // not join may still write it, so it is kept and the drain fails naming it.
  const producers={joined:true};
  registerCommandCloser('rust-inputs capture',{close:()=>{
    if(!producers.joined)throw Error('rust-inputs capture: '+capture+' kept: tests.mjs was killed before it joined the observers writing it');
    rmSync(capture,{recursive:true,force:true});
  }});
  mkdirSync(capture,{recursive:true});
  const trace=mkdtempSync(join(capture,'trace-')),reports=join(capture,'reports');
  // The traced run is this step's own tests.mjs, in this step's environment.
  process.env.NTS_RUST_INPUT_TRACE=trace;
  const {tests,beside,peaks,endedAt}=await tracedTests(trace,reports,producers);
  if(tests.error||tests.signal){
    await beside?.session.close();
    throw new ToolingInstrumentError('tooling-setup','rust-inputs: traced tests '+(tests.signal?'killed by '+tests.signal:'not started: '+tests.error?.message));
  }
  const testStatus=tests.status??1;
  let failedTargets:string[]=[];
  if(testStatus!==0){
    console.log(`  the traced tests exited ${testStatus}; their own step reports why`);
    // The failed replay receipt also attests that its raw observations completed.
    try{failedTargets=readFailedReplayTargets(trace);}
    catch(error){
      if(isCommandExit(error))throw error;
      diagnostic('rust-inputs: no failed replay target identity: '+String(error));
      await beside?.session.close();
      exitCommand(testStatus);
    }
  }
  const replayRows=[...new Set(failedTargets)].sort().map(target=>['target',target] as const);
  const record=join(run,'rust-inputs.coverage.json');
  let result;
  try{
    // After a red replay, only the separate reporter may publish a verdict: it
    // is handed what the session validated against the manifest, and decides.
    if(replayRows.length){
      let validated:ValidatedCapture[]=[];
      try{if(beside)validated=await validatedBeside(trace,reports,beside);}
      finally{await beside?.session.close();}
      if(beside?.session.failure)throw beside.session.failure;
      result=measureCoverageAfterRed(trace,reports,record,{...(beside?{declarations:beside.declarations}:{}),validated});
    }
    else{
      try{result=await measureCoverage(trace,reports,record,beside);}
      finally{await beside?.session.close();}
      if(beside?.session.failure)throw beside.session.failure;
    }
    const peak=peaks.stop(),gib=(bytes:number)=>(bytes/2**30).toFixed(2)+' GiB';
    console.log(`  coverage: ${((clock.now()-endedAt)/1000).toFixed(1)} s after the tests ended`
      +(peak?`; the step's charge peaked at ${gib(peak.tests)} beside the tests, ${gib(peak.after)} after them`:''));
  }
  catch(error){
    if(isCommandExit(error))throw error;
    const reason='rust-inputs coverage: '+String(error);
    if(replayRows.length){
      diagnostic('NOT MEASURED: '+reason);
      process.stdout.write(failureIdentityFrame('rust-inputs',replayRows,['path']));
      try{publishStepInstrument('completed-regression',reason,process.env,replayRows.length);}
      catch(publication){
        if(isCommandExit(publication))throw publication;
        const code=(publication as NodeJS.ErrnoException|null)?.code??String(publication);
        diagnostic('rust-inputs instrument unwritten: '+code);
      }
      exitCommand(testStatus);
    }
    if(typeof error==='object'&&diskFull(error))throw error;
    console.error('NOT MEASURED: '+reason);
    publishToolingFailure(new ToolingInstrumentError('tooling-setup',reason,{cause:error}));exitCommand(2);
  }
  const {lines,missedPaths}=result;
  for(const line of lines)console.log(line);
  if(missedPaths.length||replayRows.length)process.stdout.write(failureIdentityFrame('rust-inputs',[
    ...missedPaths.map(path=>['path',path] as const),
    ...replayRows,
  ]));
  exitCommand(testStatus||(missedPaths.length?1:0));
});
