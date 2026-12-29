// Node's answers to the TypeScript cases, kept by one machine between its own
// runs, so an answer nothing has changed is not measured again. A kept answer
// is an offer, not a verdict: a run asks for each case of its population, and
// gets the answer back only when the case's source, the node that gave it, the
// harness and oracle that ran it, and every fact it read from the host are the
// ones this run has. Anything else, a damaged file included, is measured again.
// The run then publishes its own reference (typescript-oracle-results.ts), so
// the backend reads kept and fresh answers alike and checks both once more.
//
// The gate and the full check never read these: they measure node themselves.
import {existsSync,mkdirSync,readFileSync,renameSync,rmSync,writeFileSync} from 'node:fs';
import {homedir} from 'node:os';
import {dirname,join,relative,sep} from 'node:path';
import {validateHostObservations,type HostObservation} from '../differential/oracle-filesystem.ts';
import {checkNodeResolutionSession,nodeResolutionDirectory,type NodeResolutionSession} from '../differential/oracle-runtime.ts';
import {ENVIRONMENT_CONTEXT} from '../differential/oracle-seal/main.ts';
import type {Context} from '../gate/environment-types.ts';
import {ToolingInstrumentError} from '../gate/step-result.ts';
import {measuredAnswer,oracleResultHash,type TypeScriptOracleResult} from './typescript-oracle-results.ts';

export const keptAnswersDirectory=()=>join(homedir(),'.cache/nts/typescript-answers');

/** What this run would measure an answer under. `identity` hashes the
 * toolchain, the harness and the oracle's own modules
 * (`typescriptOracleIdentity`); `session` is the run's node. */
export type AnswerRun={
  identity:string;session:NodeResolutionSession;
  /** The run's own folder, the checkout, and the folder of the cases' generated projects. */
  run:string;repository:string;inputs:string;
};
type KeptCase=Omit<TypeScriptOracleResult,'observations'|'dependencyObservations'>&{facts:number[]};

/** The folder a run made for itself. A command may own a temporary inside its
 * run's (host-environment.ts's `ownTemporary`), whose place says nothing. */
export const runFolder=(temporary:Context['temporary']):string=>dirname((temporary.enclosing??temporary).path);

/** The sealed run this process belongs to: its folder, and the node every case of it uses. */
export function sealedRun(env:NodeJS.ProcessEnv=process.env):{run:string;session:NodeResolutionSession}{
  const context=JSON.parse(env[ENVIRONMENT_CONTEXT]??'null') as Context|null;
  if(!context?.temporary)throw new ToolingInstrumentError('tooling-setup','kept answers are read only inside a sealed run');
  const session=JSON.parse(readFileSync(join(nodeResolutionDirectory(context.resolutionOwner),'holder.json'),'utf8')) as NodeResolutionSession;
  checkNodeResolutionSession(session,session.options);
  return {run:runFolder(context.temporary),session};
}

const within=(folder:string,path:string)=>path===folder||path.startsWith(folder+sep);
const sealedLine=(value:unknown)=>{const text=JSON.stringify(value);return oracleResultHash(text)+' '+text;};
/** A whole line's value; a truncated or edited line no longer has its hash, and says nothing. */
function lineValue(line:string):unknown[]|undefined{
  const text=line.slice(65);
  return line[64]===' '&&oracleResultHash(text)===line.slice(0,64)?JSON.parse(text) as unknown[]:undefined;
}
/** A fact with one folder name in place of another, in its path and in what was read there. */
function moved<T>(value:T,swaps:readonly (readonly [string,string])[]):T{
  if(typeof value==='string'){
    const swap=swaps.find(([from])=>within(from,value));
    return swap?swap[1]+value.slice(swap[0].length) as T:value;
  }
  if(Array.isArray(value))return value.map(item=>moved(item,swaps)) as T;
  if(value&&typeof value==='object')return Object.fromEntries(Object.entries(value).map(([key,item])=>[key,moved(item,swaps)])) as T;
  return value;
}

export function openKeptAnswers(directory:string,{identity,session,run,repository,inputs}:AnswerRun){
  // One folder per set of conditions, so checkouts with different harnesses do
  // not replace each other's answers and the ordinary cleanup removes one
  // nothing adds to any more. A lookup that climbs from a project to
  // the root means the same only where the projects lie in the same place.
  const {nodeVersion,nodeSha256,options,conditions,helperSha256}=session;
  const header={version:1,identity,node:{nodeVersion,nodeSha256,options,conditions,helperSha256},runs:dirname(run),inputs:relative(run,inputs)};
  const file=join(directory,oracleResultHash(JSON.stringify(header)),'answers.jsonl');
  const names=[[run,'<run>'],[repository,'<repository>']] as const,places=names.map(([place,name])=>[name,place] as const);
  const facts=new Map<number,HostObservation>(),ids=new Map<string,number>(),cases=new Map<string,KeptCase>(),holds=new Map<number,boolean>();
  const remember=(id:number,fact:HostObservation)=>{facts.set(id,fact);ids.set(JSON.stringify(fact),id);};
  const [first,...lines]=existsSync(file)?readFileSync(file,'utf8').split('\n').filter(Boolean).map(lineValue):[];
  if(JSON.stringify(first)===JSON.stringify(['header',header]))for(const line of lines){
    if(line?.[0]==='fact')remember(line[1] as number,line[2] as HostObservation);
    else if(line?.[0]==='case')cases.set((line[1] as KeptCase).path,line[1] as KeptCase);
  }
  let next=Math.max(-1,...facts.keys())+1,changed=false;
  const here=(id:number)=>moved(facts.get(id)!,places);
  /** Replayed once a run: the cases share most of their facts, and the reference replays them again. */
  const holding=(id:number):boolean=>{
    let held=holds.get(id);
    if(held===undefined){
      held=facts.has(id);
      if(held)try{validateHostObservations([here(id)]);}catch{held=false;}
      holds.set(id,held);
    }
    return held;
  };
  return {
    file,
    /** The kept answer to this source, or nothing when it has to be measured. */
    take(path:string,sourceSha256:string):TypeScriptOracleResult|undefined{
      const kept=cases.get(path);
      if(!kept||kept.sourceSha256!==sourceSha256||!kept.facts.every(holding))return undefined;
      const {facts:own,...answer}=kept,row={...answer,observations:own.map(here)};
      measuredAnswer(row);
      return row;
    },
    /** Remember one fresh answer. Its generated project is left out: the
     * source and the harness, both checked, are all it is made from. */
    keep(row:TypeScriptOracleResult):void{
      measuredAnswer(row);
      const {observations,dependencyObservations,...answer}=row,project=join(inputs,oracleResultHash(row.path));
      const own=[...observations,...dependencyObservations??[]].filter(({path})=>!within(project,path)).map(observation=>{
        const fact=moved(observation,names),known=ids.get(JSON.stringify(fact));
        if(known!==undefined)return known;
        remember(next,fact);
        return next++;
      });
      cases.set(row.path,{...answer,facts:[...new Set(own)]});changed=true;
    },
    save():void{
      if(!changed)return;
      const used=new Set([...cases.values()].flatMap(kept=>kept.facts)),partial=file+'.'+process.pid+'.partial';
      mkdirSync(dirname(file),{recursive:true});
      try{
        writeFileSync(partial,[['header',header],...[...facts].filter(([id])=>used.has(id)).map(([id,fact])=>['fact',id,fact]),
          ...[...cases.values()].map(kept=>['case',kept])].map(line=>sealedLine(line)+'\n').join(''));
        renameSync(partial,file);
      }finally{rmSync(partial,{force:true});}
    },
  };
}
