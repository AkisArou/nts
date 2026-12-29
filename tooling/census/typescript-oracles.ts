import {oracleCommandOptions} from '../gate/oracle-entry-options.ts';
import {runAsCommand} from "../differential/command-entry/main.ts";
import {withPreparedOracle} from '../gate/canonical-environment.ts';
import {dataDirectory} from '../gate/reader-inputs/main.ts';
// A run's backends share one measured Node answer per case. Only original
// inputs and authenticated evidence survive each admitted attempt; its
// executable snapshot is finalized and removed before the next dispatch.
//
// Two owners measure through here: the gate's `typescript-oracles` step, whose
// answers always come from node in that run, and `conformance262.ts
// --kept-answers`, outside the gate, which first takes the answers its machine
// kept (differential/kept-answers.ts) and measures only the cases those do not answer.
import { mkdirSync,readFileSync } from 'node:fs';
import {join,relative,sep} from 'node:path';
import { fileURLToPath } from 'node:url';
import { availableParallelism } from 'node:os';
import {REPOSITORY} from '../differential/oracle-services.ts';
import { acquireToken } from '../gate/tokens.mjs';
import { ToolingInstrumentError,publishToolingFailure } from '../gate/step-result.ts';
import { populationOf } from './project.ts';
import { parseTypeScriptRecord } from './typescript-record.ts';
import { selectTypescript,typescriptOracleIdentity,materialiseTypeScriptOracleProject,type Selected } from './suites/typescript.ts';
import { ownCensusScratch } from './census-scratch.ts';
import { memoryRun,closeMemoryRun } from './worker-memory.ts';
import { runMemoryWorkers } from './worker-pool.ts';
import { createTypeScriptOracleResults,oracleResultHash,type TypeScriptOracleResult,type TypeScriptOracleResults } from './typescript-oracle-results.ts';
import { typeScriptOracleDirectory } from './typescript-oracle-capture.ts';
import { removeOracleSnapshot } from '../differential/oracle-snapshot.ts';
import { keptAnswersDirectory,openKeptAnswers,sealedRun } from '../differential/kept-answers.ts';
import type { NodeResolutionSession } from '../differential/oracle-runtime.ts';
const TYPESCRIPT_CASES=dataDirectory(new URL('../../tests/typescript/',import.meta.url));

/** Use precisely each backend's population rule, then take its union. Pending
 * cases with no recorded row are left to the record policy, not executed here. */
export function typeScriptOraclePopulation(records:Selected[],named:{backend:string;file:string;text:string}[],sample=0):string[]{
  const wanted=new Set<string>();
  for(const record of named){
    const selected=populationOf(records,{sample,backend:record.backend,named:record});
    if('refused' in selected)throw new ToolingInstrumentError('tooling-setup',selected.refused);
    for(const row of selected.population)wanted.add(row.path);
  }
  return records.filter(row=>wanted.has(row.path)).map(row=>row.path);
}

type TypeScriptAnswer=Omit<TypeScriptOracleResult,'observations'|'dependencyObservations'>;
/** Answer these cases once, in this run's own reference. `kept` also offers
 * this machine's earlier answers, and keeps the ones measured now. */
export async function measureTypeScriptAnswers({paths,jobs,scratch,kept=false}:{paths:string[];jobs:number;scratch:string;kept?:boolean}):Promise<TypeScriptOracleResults&{measured:number}>{
  const directory=typeScriptOracleDirectory(),inputs=join(directory,'inputs'),results=join(directory,'results');
  mkdirSync(inputs,{recursive:true});mkdirSync(results,{recursive:true});
  const identity=oracleResultHash(JSON.stringify(typescriptOracleIdentity())),writer=createTypeScriptOracleResults(results,identity);
  const current=kept?sealedRun():undefined;
  const answers=current&&openKeptAnswers<TypeScriptAnswer>(keptAnswersDirectory('typescript'),{identity,...current,repository:REPOSITORY});
  const sources=new Map(paths.map(path=>[path,readFileSync(join(REPOSITORY,path),'utf8')]));
  const missing=paths.filter(path=>{
    const kept=answers?.take(path,oracleResultHash(sources.get(path)!));
    if(kept)writer.add({...kept.answer,observations:kept.observations},current!.session);
    return !kept;
  });
  // These are small original program inputs, not snapshots. Make their
  // namespace stable before any captured directory listing is consulted.
  for(const path of missing)materialiseTypeScriptOracleProject(sources.get(path)!,join(inputs,oracleResultHash(path)));
  let done=0;
  const errors:string[]=[],report=(message:string)=>process.stderr.write('  '+message+'\n');
  if(missing.length)await runMemoryWorkers({
    paths:missing,jobs:Math.min(jobs,missing.length),memory:memoryRun(),workerBytes:Number(process.env.NTS_CENSUS_MEMORY_CAP_KB??6_000_000)*1024,
    key:'typescript-oracles',what:'TypeScript oracle references',token:(path,signal)=>acquireToken({project:path,backend:'node'},signal),
    args:index=>[fileURLToPath(new URL('./attempt262-worker.ts',import.meta.url)),join(scratch,'w'+index),'','',REPOSITORY,'0','','c','roots','oracle',inputs],
    report,onRow:(row:{path:string;bucket:string;why?:string;result?:TypeScriptOracleResult;session?:NodeResolutionSession})=>{
      if(row.bucket!=='oracle-reference'||!row.result||!row.session)errors.push(row.path+': '+(row.why??row.bucket));
      else{
        writer.add(row.result,row.session);
        // Its generated project is left out: the source and the harness, both checked, are all it is made from.
        const {observations,dependencyObservations=[],...answer}=row.result,project=join(inputs,oracleResultHash(row.path));
        answers?.keep(row.path,answer.sourceSha256,answer,[...observations,...dependencyObservations].filter(({path})=>path!==project&&!path.startsWith(project+sep)));
      }
      if(++done%500===0)report(`${done}/${missing.length} oracle references finalized`);
    },
  });
  if(errors.length)throw new ToolingInstrumentError('tooling-setup','TypeScript oracle references were not measured:\n'+errors.join('\n'));
  if(done!==missing.length)throw new ToolingInstrumentError('tooling-setup',`TypeScript oracle references incomplete: ${done}/${missing.length}`);
  // Drain scopes and remove worker snapshots before the last input replay
  // and publication. Retained originals are under the run's capture owner.
  await closeMemoryRun();removeOracleSnapshot(scratch);
  const ready=writer.publish();
  answers?.save();
  return {...ready,measured:missing.length};
}

export async function produceTypeScriptOracles({sample=0,jobs=Math.min(8,availableParallelism())}={}):Promise<void>{
  const {path:scratch,cleanup}=ownCensusScratch(closeMemoryRun);
  try{
    const under=relative(REPOSITORY,fileURLToPath(TYPESCRIPT_CASES));
    const records=selectTypescript(REPOSITORY,under);
    const named=['c','llvm','jvm'].map(backend=>{
      const file=join(REPOSITORY,'results/typescript',backend,'cases.tsv'),text=readFileSync(file,'utf8');
      const parsed=parseTypeScriptRecord(text);
      if(parsed.metadata.backend!==backend||parsed.metadata.under!==under)throw new ToolingInstrumentError('tooling-setup','TypeScript oracle record selection differs: '+file);
      return {backend,file,text};
    });
    const paths=typeScriptOraclePopulation(records,named,sample);
    if(!Number.isSafeInteger(jobs)||jobs<1||!Number.isSafeInteger(sample)||sample<0)throw new ToolingInstrumentError('tooling-setup','invalid TypeScript oracle worker or sample count');
    const ready=await measureTypeScriptAnswers({paths,jobs,scratch});
    process.stdout.write(`  TypeScript oracle references: ${ready.count} measured once for C, LLVM and the JVM\n`);
  }finally{await cleanup();}
}

runAsCommand(import.meta.url,async()=>{
  await withPreparedOracle(()=>{}, {entry:import.meta.url,ambient:true,owned:oracleCommandOptions(process.env,{NTS_CENSUS_MEMORY_CAP_KB:'nonnegative'})});
  const value=(name:string,fallback:number)=>{const at=process.argv.indexOf(name);return at<0?fallback:Number(process.argv[at+1]);};
  try{await produceTypeScriptOracles({sample:value('--sample',0),jobs:value('--jobs',Math.min(8,availableParallelism()))});}
  catch(error){const failure=error instanceof ToolingInstrumentError?error:new ToolingInstrumentError('tooling-setup',String(error instanceof Error?error.stack:error));publishToolingFailure(failure);process.stderr.write(failure.message+'\n');process.exitCode=2;}
});
