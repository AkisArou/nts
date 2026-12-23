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
// The capture lives in the step's own temporary, whose disk the runner admits
// before the step's slots and memory and names to it (run.mjs,
// NTS_GATE_STEP_DISK); the step writes only beneath it, and removes it once
// checked. coverage.json in the run directory keeps
// the result.
import {spawnSync} from 'node:child_process';
import {mkdirSync,mkdtempSync,rmSync} from 'node:fs';
import {join} from 'node:path';
import {fileURLToPath} from 'node:url';
import {runAsCommand,exitCommand,isCommandExit,registerCommandCloser} from '../differential/command-entry/main.ts';
import {ENVIRONMENT_CONTEXT} from '../differential/oracle-seal/main.ts';
import type {Context} from './environment-types.ts';
import {durableRecord} from './durable-record.ts';
import {DIAGNOSTIC_ONLY_PREFIX,ToolingInstrumentError,diskFull,publishStepInstrument,publishToolingFailure} from './step-result.ts';
import {coverageOfCaptures,traceCaptures,declaredRustInputs,trackedPaths,describeCoverage,testReach} from './rust-input-coverage.ts';
import {withoutStepInstrument} from './canonical-environment.ts';
import {infrastructureProbe} from './infrastructure-probe.ts';
import {gitArguments} from './git-arguments/main.ts';
import {readFailedReplayTargets} from './rust-test-inputs.ts';
import {failureIdentityFrame} from './failure-identity.ts';
import {capturePool} from './rust-input-coverage-pool.ts';

const TESTS=fileURLToPath(new URL('./tests.mjs',import.meta.url));
const COVERAGE_ONLY='--coverage-after-replay';

async function measureCoverage(trace:string,reports:string,record:string){
  const root=infrastructureProbe({purpose:'rust-inputs tree',command:'git',args:gitArguments(['rev-parse','--show-toplevel']),cwd:process.cwd()}).stdout.trim();
  const captures=traceCaptures(root,trace),targets=declaredRustInputs(root),tracked=trackedPaths(root);
  // The step's slots, idle once its tests end, validate the captures at once.
  // Registered after the capture's closer, the pool drains before the capture
  // its workers read and write is removed.
  const result=await coverageOfCaptures({root,captures,reports,targets,tracked,reach:testReach,pool:capturePool(),register:registerCommandCloser});
  durableRecord(record,{version:1,...result});
  return {lines:describeCoverage(result),missedPaths:[...new Set(result.missed.map(gap=>gap.path||'.'))].sort()};
}

function measureCoverageAfterRed(trace:string,reports:string,record:string):Awaited<ReturnType<typeof measureCoverage>>{
  // Coverage and every tool it launches can report its own errors. Only this
  // reporter can publish a verdict once the replay has completed red.
  const env=withoutStepInstrument(process.env);
  const coverage=spawnSync(process.execPath,[fileURLToPath(import.meta.url),COVERAGE_ONLY,trace,reports,record],
    {env,encoding:'utf8',maxBuffer:16*1024*1024});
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
    console.log(JSON.stringify(await measureCoverage(trace,reports,record)));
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
  registerCommandCloser('rust-inputs capture',{close:()=>{rmSync(capture,{recursive:true,force:true});}});
  mkdirSync(capture,{recursive:true});
  const trace=mkdtempSync(join(capture,'trace-')),reports=join(capture,'reports');
  // The traced run is this step's own tests.mjs, in this step's environment.
  process.env.NTS_RUST_INPUT_TRACE=trace;
  const tests=spawnSync(process.execPath,[TESTS],{stdio:'inherit'});
  if(tests.error||tests.signal)throw new ToolingInstrumentError('tooling-setup','rust-inputs: traced tests '+(tests.signal?'killed by '+tests.signal:'not started: '+tests.error?.message));
  const testStatus=tests.status??1;
  let failedTargets:string[]=[];
  if(testStatus!==0){
    console.log(`  the traced tests exited ${testStatus}; their own step reports why`);
    // The failed replay receipt also attests that its raw observations completed.
    try{failedTargets=readFailedReplayTargets(trace);}
    catch(error){
      if(isCommandExit(error))throw error;
      diagnostic('rust-inputs: no failed replay target identity: '+String(error));
      exitCommand(testStatus);
    }
  }
  const replayRows=[...new Set(failedTargets)].sort().map(target=>['target',target] as const);
  const record=join(run,'rust-inputs.coverage.json');
  let result;
  try{
    result=replayRows.length?measureCoverageAfterRed(trace,reports,record):await measureCoverage(trace,reports,record);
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
