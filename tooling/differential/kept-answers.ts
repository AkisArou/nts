// Node's answers, kept by one machine between its own runs, so an answer
// nothing has changed is not measured again. Two owners keep theirs here: the
// TypeScript cases (census/typescript-oracles.ts) and the program corpus
// (program-kept-answers.ts).
//
// A kept answer is an offer, not a verdict: a run asks for each case it needs,
// and gets the answer back only when the question it asks of node, the node
// that answered, the harness and oracle that ran it, and every fact that was
// read from the host are the ones this run has. Anything else, a damaged file
// included, is measured again. The run then publishes its own reference, so the
// backends read kept and fresh answers alike and check both once more.
import {createHash} from 'node:crypto';
import {existsSync,mkdirSync,readFileSync,renameSync,rmSync,writeFileSync} from 'node:fs';
import {homedir} from 'node:os';
import {basename,dirname,join,sep} from 'node:path';
import {validateHostObservations,type HostObservation} from './oracle-filesystem.ts';
import {checkNodeResolutionSession,nodeResolutionDirectory,type NodeResolutionSession} from './oracle-runtime.ts';
import {ENVIRONMENT_CONTEXT} from './oracle-seal/main.ts';
import type {Context} from '../gate/environment-types.ts';
import {ToolingInstrumentError} from '../gate/step-result.ts';

const KEPT={typescript:'nts/typescript-answers',program:'nts/program-answers'} as const;
/** Where a suite's answers are kept, unless a test names a place of its own. */
export const keptAnswersDirectory=(suite:keyof typeof KEPT)=>join(homedir(),'.cache',KEPT[suite]);

/** What this run would measure an answer under. `identity` hashes the
 * toolchain, the harness and the oracle's own modules; `session` is the run's node. */
export type AnswerRun={
  identity:string;session:NodeResolutionSession;
  /** The run's own folder, and the checkout. */
  run:string;repository:string;
};
/** One answer's facts as they are stored: a host fact under names that hold in
 * any run and checkout. `text` stands for the bytes of a file the run wrote:
 * their hash with this run's folders named, not spelled out. */
type KeptFact=HostObservation|{kind:'file';path:string;text:string};
type KeptCase={subject:string;question:string;answer:unknown;facts:number[]};

const hash=(value:string|Uint8Array)=>createHash('sha256').update(value).digest('hex');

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
const sealedLine=(value:unknown)=>{const text=JSON.stringify(value);return hash(text)+' '+text;};
/** A whole line's value; a truncated or edited line no longer has its hash, and says nothing. */
function lineValue(line:string):unknown[]|undefined{
  const text=line.slice(65);
  return line[64]===' '&&hash(text)===line.slice(0,64)?JSON.parse(text) as unknown[]:undefined;
}
/** Every folder above these. */
function above(paths:readonly string[]):string[]{
  const folders=new Set<string>();
  for(let path of paths)while(dirname(path)!==path)folders.add(path=dirname(path));
  return [...folders];
}
const RUN='<run>',REPOSITORY='<repository>',ABOVE='<above>';
/** One question, whatever the asker says it with. */
export const questionOf=(...parts:unknown[]):string=>hash(JSON.stringify(parts));

/** This run's own folders and their names: what differs between two runs that ask the same. */
export function runNames({run,repository}:Pick<AnswerRun,'run'|'repository'>){
  // The longer folder first: one of them may lie inside the other.
  const names=([[run,RUN],[repository,REPOSITORY]] as const).toSorted(([a],[b])=>b.length-a.length);
  return {
    /** A text that spells out a folder of this run, with the folder's name instead. */
    text:(value:string)=>names.reduce((text,[folder,name])=>text.replaceAll(folder,name),value),
    path(value:string):string{const own=names.find(([folder])=>within(folder,value));return own?own[1]+value.slice(own[0].length):value;},
    place(value:string):string{const own=names.find(([,name])=>within(name,value));return own?own[0]+value.slice(own[1].length):value;},
  };
}
/** A fact's value with each path in it renamed. */
function renamed<T>(value:T,rename:(path:string)=>string):T{
  if(typeof value==='string')return rename(value) as T;
  if(Array.isArray(value))return value.map(item=>renamed(item,rename)) as T;
  if(value&&typeof value==='object')return Object.fromEntries(Object.entries(value).map(([key,item])=>[key,renamed(item,rename)])) as T;
  return value;
}

export function openKeptAnswers<Answer extends object>(directory:string,conditions:AnswerRun){
  // One folder per set of conditions, so checkouts with different harnesses do
  // not replace each other's answers and the ordinary cleanup removes one
  // nothing adds to any more.
  const {identity,session,run,repository}=conditions;
  const {nodeVersion,nodeSha256,options,conditions:exports,helperSha256}=session;
  const header={version:2,identity,node:{nodeVersion,nodeSha256,options,conditions:exports,helperSha256}};
  const file=join(directory,hash(JSON.stringify(header)),'answers.jsonl');
  const names=runNames(conditions),outside=above([run,repository]);
  const facts=new Map<number,KeptFact>(),ids=new Map<string,number>(),cases=new Map<string,KeptCase>(),held=new Map<number,HostObservation[]|null>();
  const remember=(id:number,fact:KeptFact)=>{facts.set(id,fact);ids.set(JSON.stringify(fact),id);};
  const [first,...lines]=existsSync(file)?readFileSync(file,'utf8').split('\n').filter(Boolean).map(lineValue):[];
  if(JSON.stringify(first)===JSON.stringify(['header',header]))for(const line of lines){
    if(line?.[0]==='fact')remember(line[1] as number,line[2] as KeptFact);
    else if(line?.[0]==='case')cases.set((line[1] as KeptCase).subject,line[1] as KeptCase);
  }
  let next=Math.max(-1,...facts.keys())+1,changed=false;

  /** A fact under names any run has. */
  const kept=(fact:HostObservation):KeptFact=>{
    // A lookup that climbs from a project to the root finds nothing above a
    // run or a checkout. It asks that of every folder on the way, wherever they lie.
    if((fact.value===false||fact.value===null)&&outside.includes(dirname(fact.path))&&!outside.includes(fact.path)&&fact.path===names.path(fact.path))
      return {...fact,path:ABOVE+sep+basename(fact.path)};
    // A file the run wrote may spell out its own folders.
    if(fact.kind==='file'&&fact.value!==null&&within(run,fact.path)){
      const bytes=readFileSync(fact.path),text=bytes.toString('latin1'),named=names.text(text);
      if(hash(bytes)!==fact.value)throw new ToolingInstrumentError('tooling-setup','a measured input changed before its answer was kept: '+fact.path);
      if(named!==text)return {kind:'file',path:names.path(fact.path),text:hash(named)};
    }
    return renamed(fact,names.path);
  };
  /** The same fact, as this run finds it, or nothing when it finds another. */
  const here=(fact:KeptFact):HostObservation[]=>{
    if('text' in fact){
      const path=names.place(fact.path),bytes=readFileSync(path);
      if(hash(names.text(bytes.toString('latin1')))!==fact.text)throw Error('a file of the run says something else: '+path);
      return [{kind:'file',path,value:hash(bytes)}];
    }
    const found=dirname(fact.path)===ABOVE?outside.map(folder=>({...fact,path:join(folder,basename(fact.path))})):[renamed(fact,names.place)];
    validateHostObservations(found);
    return found;
  };
  /** Replayed once a run: the cases share most of their facts, and the reference replays them again. */
  const holding=(id:number):HostObservation[]|null=>{
    let found=held.get(id);
    if(found===undefined){
      const fact=facts.get(id);found=null;
      if(fact)try{found=here(fact);}catch{/* Not the host that gave the answer. */}
      held.set(id,found);
    }
    return found;
  };
  return {
    file,
    /** The subjects with an answer here, whether or not it still holds. */
    has:(subject:string):boolean=>cases.has(subject),
    /** The kept answer to this question, or nothing when it has to be measured. */
    take(subject:string,question:string):{answer:Answer;observations:HostObservation[]}|undefined{
      const row=cases.get(subject);
      if(!row||row.question!==question)return undefined;
      const observations:HostObservation[]=[];
      for(const id of row.facts){const found=holding(id);if(!found)return undefined;observations.push(...found);}
      return {answer:row.answer as Answer,observations};
    },
    /** Remember one answer node just gave, and what it read. An answer that
     * says where it was measured holds nowhere else, and is not kept. */
    keep(subject:string,question:string,answer:Answer,observations:readonly HostObservation[]):boolean{
      const text=JSON.stringify(answer);
      if(names.text(text)!==text)return false;
      const own=observations.map(observation=>{
        const fact=kept(observation),known=ids.get(JSON.stringify(fact));
        if(known!==undefined)return known;
        remember(next,fact);
        return next++;
      });
      cases.set(subject,{subject,question,answer,facts:[...new Set(own)]});changed=true;
      return true;
    },
    forget(subject:string):void{if(cases.delete(subject))changed=true;},
    save():void{
      if(!changed)return;
      const used=new Set([...cases.values()].flatMap(row=>row.facts)),partial=file+'.'+process.pid+'.partial';
      mkdirSync(dirname(file),{recursive:true});
      try{
        writeFileSync(partial,[['header',header],...[...facts].filter(([id])=>used.has(id)).map(([id,fact])=>['fact',id,fact]),
          ...[...cases.values()].map(row=>['case',row])].map(line=>sealedLine(line)+'\n').join(''));
        renameSync(partial,file);
      }finally{rmSync(partial,{force:true});}
    },
  };
}
export type KeptAnswers<Answer extends object>=ReturnType<typeof openKeptAnswers<Answer>>;
