import {isCommandExit,runAsCommand} from "./command-entry/main.ts";
import {withPreparedOracle} from '../gate/canonical-environment.ts';
// One producer owns the SDK; consumers read authenticated answers after it
// exits. A bounded warm pool amortizes SDK startup without retaining its heaps.
//
// A run someone starts to check a change first takes the answers this machine
// kept (program-kept-answers.ts) and measures the rest. Every other run
// measures each program, and holds what was kept to it.
import {mkdirSync,writeFileSync} from 'node:fs';
import {spawnSync} from 'node:child_process';
import {dirname,isAbsolute,join} from 'node:path';
import {fileURLToPath} from 'node:url';
import {availableParallelism} from 'node:os';
import {REPOSITORY} from './oracle-services.ts';
import {oracleRecipeIdentity} from './oracle-runtime.ts';
import {OracleFilesystem,type HostObservation} from './oracle-filesystem.ts';
import {readRecords,fixtureOf,generatedBenchmarkProject,type OracleTable} from './oracle-records.ts';
import {createProgramOracleResults} from './oracle-result-publisher.ts';
import {resultHash,type ProgramAnswer,type ProgramCapture} from './oracle-results.ts';
import {programOracleDirectory} from './oracle-result-scope.ts';
import {keptAnswersDirectory} from './kept-answers.ts';
import {openKeptPrograms,programAnswersRuleFrom,NOT_KEPT,PROGRAM_ANSWERS_REPORT,type Asked,type NotKept,type ProgramAnswersReport,type ProgramAnswersRule} from './program-kept-answers.ts';
export {programOracleDirectory} from './oracle-result-scope.ts';
import {OUTCOMES,outcomeFixtures,runMode,materialise} from '../conformance/outcomes-project.ts';
import {ownCensusScratch} from '../census/census-scratch.ts';
import {memoryRun,closeMemoryRun,workerCapBytes} from '../census/worker-memory.ts';
import {runMemoryWorkers} from '../census/worker-pool.ts';
import {ToolingInstrumentError,publishToolingFailure} from '../gate/step-result.ts';
import {readsProgram} from '../gate/program-oracle-consumers.ts';

/**
 * What a program holds, measured as it runs: its worker's scope over the
 * program (the SDK, the planner and the supervisor, on the kernel's basis,
 * page cache included) and its oracle's own resident scope. Each program's
 * token is sized by the shared case lease: its measured history, or live use
 * and margin before the first measurement.
 */
export type ProgramMemory={scopePeakBytes:number;oraclePeakBytes:number|null};
/** A program that leaves its worker holding more than this is followed by a fresh worker. */
export const PROGRAM_WORKER_RECYCLE_BYTES=512*2**20;

export const PROGRAM_EMIT_PROJECTS=Object.freeze([
  'a-boolean-guard-on-an-enum-or-module-constant',
  'a-declared-value-is-not-an-arrival-proof','a-mixed-default-export-with-shorthand',
  'a-namespace-ambient-follows-emission','a-typed-literal-assertion-keeps-its-value',
  'an-enum-across-a-module','an-enum-member-read-by-its-name','an-erased-const-enum-namespace-is-skipped-by-an-ambient-read',
  'classes','enums','string-enum',
]);
export type ProgramOracleTask={subject:string;project:string;entry:string;mode:'calls'|'observation';program:boolean;observations:HostObservation[]};
export const OUTCOME_REFUSAL_CONTROL = 'function classify(text: string): boolean { return eval("text.length === 3"); }\nobserve("r", String(classify("abc")));\ndone();\n';
export const OUTCOME_CONTROLS=Object.freeze([
  {name:'control',text:'observe("sum", String(1 + 2));\ndone();\n'},
  {name:'refusal',text:OUTCOME_REFUSAL_CONTROL},
  {name:'unchecked',text:'const xs = [1, 2];\nobserve("past the end", String(xs["ab".length]));\ndone();\n',options:{noUncheckedIndexedAccess:true}},
  {name:'typed',text:'const xs = [1, 2];\nobserve("past the end", String(xs["ab".length]));\ndone();\n'},
]);
/** The JVM arm checks this generated program before its fixture corpus. Keep
 * generation in the producer, so the consumer has no uncaptured extra project. */
export function sweepOracleTask(directory:string):ProgramOracleTask{
  const fs=new OracleFilesystem(),generator=fileURLToPath(new URL('../sweep/sweep.mjs',import.meta.url));
  if(!fs.readBytes(generator))throw new ToolingInstrumentError('tooling-setup','JVM sweep generator is missing');
  const generated=spawnSync(process.execPath,[generator],{encoding:'utf8',maxBuffer:16*1024**2});
  if(generated.error||generated.status!==0)throw new ToolingInstrumentError('tooling-setup','JVM sweep generation failed: '+String(generated.error??generated.stderr));
  const project=join(directory,'inputs/jvm-sweep'),entry=join(project,'src/main.ts');
  mkdirSync(dirname(entry),{recursive:true});writeFileSync(entry,generated.stdout);
  const pkg=fs.readBytes(fileURLToPath(new URL('../../package.json',import.meta.url)));
  if(!pkg)throw new ToolingInstrumentError('tooling-setup','JVM sweep module format is missing');
  writeFileSync(join(project,'package.json'),pkg);
  writeFileSync(join(project,'tsconfig.json'),JSON.stringify({extends:fileURLToPath(new URL('../../tsconfig.fixtures.json',import.meta.url)),include:['src']}));
  return {subject:'gate/jvm-sweep',project:join(project,'tsconfig.json'),entry,mode:'calls',program:false,observations:fs.captured()};
}

/** A recorded budget is work to retry, and a whole program is run whole. */
export function hasOracleWork(row:{kind:string;count?:number}):boolean{
  return row.kind==='budget'||row.kind==='program'||row.kind==='measured'&&!!row.count;
}
/**
 * The entry each fixture's program oracle plans: its row's, or its plan
 * budget's, which is a budget too and so work to retry. A fixture has one.
 */
export function programOracleSources(table:Pick<OracleTable,'rows'|'unplanned'>):string[]{
  const sources=new Map<string,string>();
  for(const row of table.rows){
    const benchmark=row.source.startsWith('benchmarks/cases/');
    if(!benchmark&&(!hasOracleWork(row)||!row.source.startsWith('tests/programs/')))continue;
    const fixture=fixtureOf(row.source);if(sources.has(fixture))throw Error('program oracle has multiple source entries: '+fixture);
    sources.set(fixture,row.source);
  }
  for(const {source} of table.unplanned??[]){
    const fixture=fixtureOf(source),known=sources.get(fixture);
    if(known!==undefined&&known!==source)throw Error('program oracle has multiple source entries: '+fixture);
    sources.set(fixture,source);
  }
  return [...sources.values()];
}
export function programOracleTasks(directory:string):ProgramOracleTask[]{
  const tasks:ProgramOracleTask[]=[];
  for(const source of programOracleSources(readRecords(REPOSITORY))){
    const benchmark=source.startsWith('benchmarks/cases/'),fixture=fixtureOf(source);
    let project=join(REPOSITORY,fixture,'tsconfig.json');
    const fs=new OracleFilesystem();
    if(benchmark&&!fs.fileExists(project))project=generatedBenchmarkProject(join(directory,'inputs/benchmarks'),REPOSITORY,fixture.split('/').at(-1)!);
    tasks.push({subject:fixture,project,entry:join(REPOSITORY,source),mode:'calls',
      program:PROGRAM_EMIT_PROJECTS.includes(fixture.split('/').at(-1)!),observations:fs.captured()});
  }
  const inputs=join(directory,'inputs');mkdirSync(inputs,{recursive:true});
  for(const name of outcomeFixtures()){
    const record=join(OUTCOMES,name,'outcome.json'),fs=new OracleFilesystem();
    if(!fs.fileExists(record))continue;
    const mode=runMode(name),project=materialise(inputs,name,join(OUTCOMES,name,'src'),mode,fs);
    tasks.push({subject:'tests/outcomes/'+name,project:join(project,'tsconfig.json'),entry:join(project,'src/main.ts'),mode:mode==='check'?'calls':'observation',program:false,observations:fs.captured()});
  }
  for(const control of OUTCOME_CONTROLS){
    const source=join(inputs,'control-sources',control.name);mkdirSync(join(source,'src'),{recursive:true});
    writeFileSync(join(source,'src/main.ts'),control.text);
    writeFileSync(join(source,'tsconfig.json'),JSON.stringify({compilerOptions:'options' in control?control.options:{}}));
    const fs=new OracleFilesystem(),project=materialise(inputs,'control-'+control.name,join(source,'src'),'build',fs);
    tasks.push({subject:'outcome-control/'+control.name,project:join(project,'tsconfig.json'),entry:join(project,'src/main.ts'),mode:'observation',program:false,observations:fs.captured()});
  }
  tasks.push(sweepOracleTask(directory));
  return tasks;
}

/** How many workers may hold an SDK at once, and how many may plan what kept answers
 * are for: a plan is short and small, and the run's tokens still bound them all. */
export const PROGRAM_WORKERS=2,PLAN_WORKERS=8;
type Row={path:string;bucket:string;why?:string;question?:string;driverSha256?:string;answer?:ProgramAnswer;capture?:ProgramCapture;memory?:ProgramMemory};

export async function produceProgramOracles({directory,jobs=Math.min(PROGRAM_WORKERS,availableParallelism()),tasks:provided,rule={take:false,why:'its caller names no rule'},kept:keptDirectory}:
  {directory:string;jobs?:number;tasks?:ProgramOracleTask[];rule?:ProgramAnswersRule;/** Where this machine keeps answers; without it, none are kept. */kept?:string}):Promise<ProgramAnswersReport>{
  if(typeof directory!=='string'||!isAbsolute(directory))throw Error('program oracle publication requires an explicit absolute root');
  const inputs=join(directory,'tasks'),results=join(directory,'results');
  mkdirSync(inputs,{recursive:true});mkdirSync(results,{recursive:true});
  // Someone checking a change needs the programs of the steps they named.
  const tasks=provided??programOracleTasks(directory).filter(({subject})=>!rule.take||readsProgram(rule.steps,subject));
  const {path:scratch,cleanup}=ownCensusScratch(closeMemoryRun);
  try{
    const {acquireToken}=await import('../gate/tokens.mjs');
    if(!Number.isSafeInteger(jobs)||jobs<1)throw Error('invalid program oracle worker count');
    const files=new Map(tasks.map(task=>[join(inputs,resultHash(task.subject)+'.json'),task]));
    for(const [file,task] of files)writeFileSync(file,JSON.stringify(task));
    const writer=createProgramOracleResults(results,oracleRecipeIdentity()),errors:string[]=[];
    const report=(message:string)=>process.stderr.write('  '+message+'\n');
    // Every worker keeps the case's hard budget; its lease separately sizes
    // admission from measured peaks or live use, at every pool width.
    const pool=(worker:string,paths:string[],width:number,onRow:(row:Row)=>void,recycle={})=>paths.length?runMemoryWorkers({paths,jobs:Math.min(width,paths.length),memory:memoryRun(),workerBytes:workerCapBytes(),...recycle,
      key:'program-oracles',what:'program oracle references',
      token:(path,signal)=>acquireToken({project:files.get(path)!.subject,backend:'node'},signal),
      args:index=>[fileURLToPath(new URL(worker,import.meta.url)),join(scratch,'w'+index),join(directory,'executables')],report,onRow}):undefined;

    // What was kept is an aid: a fault in it is said, and node is asked instead.
    let store:ReturnType<typeof openKeptPrograms>|undefined;
    const aided=<T>(what:string,use:(store:ReturnType<typeof openKeptPrograms>)=>T):T|undefined=>{
      if(!store)return undefined;
      try{return use(store);}
      catch(error){if(isCommandExit(error))throw error;store=undefined;report(`kept answers are not used any more in this run: ${what}: ${String(error)}`);return undefined;}
    };
    if(keptDirectory!==undefined)try{store=openKeptPrograms(keptDirectory);}catch(error){if(isCommandExit(error))throw error;report('kept answers are not used in this run: '+String(error));}
    const take=(file:string,asked:Asked)=>{
      const found=aided('taking one',store=>store.take(files.get(file)!,asked));
      if(!found)return false;
      writer.add(found.answer,found.capture);
      if(found.answer.kind==='budget'){budgets++;overBound++;report('ORACLE BUDGET: '+found.answer.subject+': '+JSON.stringify(found.answer.budget));}
      return true;
    };
    const missing=new Set(files.keys());
    let done=0,budgets=0,overBound=0,compared=0;
    if(rule.take&&store){
      const planning:string[]=[];
      for(const [file,task] of files){
        if(!store?.has(task.subject))continue;
        if(task.mode==='calls')planning.push(file);
        else if(take(file,store.asks(task)))missing.delete(file);
      }
      // A plan that fails is the measuring worker's to report.
      await pool('./program-plan-worker.ts',planning,PLAN_WORKERS,row=>{if(row.bucket==='oracle-plan'&&take(row.path,row))missing.delete(row.path);});
    }
    const taken=files.size-missing.size;
    const differed:string[]=[],unkept=new Map<NotKept,string[]>();
    await pool('./program-oracle-worker.ts',[...missing],jobs,row=>{
      const task=files.get(row.path)!,{answer,capture}=row;
      if(row.bucket!=='oracle-reference'||!answer||!capture)errors.push(row.path+': '+(row.why??row.bucket));
      else{
        writer.add(answer,capture);if(answer.kind==='budget')budgets++;
        aided('keeping '+task.subject,store=>{
          const wrong=store.differs(task,row,answer);
          if(wrong!==undefined)compared++;
          if(wrong)differed.push(task.subject);
          const why=store.keep(task,row,answer,capture,row.path);
          if(why)unkept.set(why,[...unkept.get(why)??[],task.subject]);
        });
      }
      if(++done%100===0)report(`${done}/${missing.size} program answers finalized`);
    },{recycleAfterCases:16,recycleAboveBytes:PROGRAM_WORKER_RECYCLE_BYTES});
    if(errors.length)throw new ToolingInstrumentError('tooling-setup','program oracle references were not measured:\n'+errors.join('\n'));
    if(done!==missing.size)throw Error(`program oracle references incomplete: ${done}/${missing.size}`);
    cleanup();const root=writer.publish();
    aided('saving them',store=>store.save());
    const say=(line:string)=>process.stdout.write('  '+line+'\n');
    say(`Program oracle references: ${root.count-budgets} answered once, ${budgets} loud budget outcomes; SDK workers drained before native execution`);
    say(rule.take?`node's answers: ${taken} kept by this machine${overBound?` (${overBound} of them over its bound, not run again)`:''}, ${done} measured`:`node's answers: 0 kept by this machine, ${done} measured: ${rule.why}`);
    for(const [why,subjects] of unkept)say(`measured every time, ${NOT_KEPT[why]}: ${subjects.length}: ${subjects.toSorted().join(', ')}`);
    if(compared)say(`kept answers held to this run's: ${compared}, ${differed.length} differ`);
    for(const subject of differed)say('KEPT ANSWER DIFFERS: '+subject+': node now answers the same question otherwise; it is measured again');
    const answers:ProgramAnswersReport={taken,measured:done,compared,differed,rule:rule.take?'takes kept answers':rule.why};
    writeFileSync(join(results,PROGRAM_ANSWERS_REPORT),JSON.stringify(answers)+'\n');
    return answers;
  }finally{cleanup();}
}

runAsCommand(import.meta.url,async()=>{
  await withPreparedOracle(()=>{}, {entry:import.meta.url,ambient:true});
  try{const at=process.argv.indexOf('--jobs');await produceProgramOracles({directory:programOracleDirectory(),jobs:at<0?undefined:Number(process.argv[at+1]),rule:programAnswersRuleFrom(),kept:keptAnswersDirectory('program')});}
  catch(error){const failure=error instanceof ToolingInstrumentError?error:new ToolingInstrumentError('tooling-setup',String(error instanceof Error?error.stack:error));publishToolingFailure(failure);process.stderr.write(failure.message+'\n');process.exitCode=2;}
});
