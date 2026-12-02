import {registerCommandCloser,runAsCommand,type CommandSignal} from "../differential/command-entry/main.ts";
// Cross-version contract: the candidate's tooling/gate/canonical-environment.ts
// exports gateEnvironment. No other version creates its environment or grants.
// Keep this process alive while the command runs: it owns resolutionOwner.
import {spawn,spawnSync,type ChildProcess,type StdioOptions,type SpawnSyncOptionsWithStringEncoding,type SpawnSyncReturns} from "node:child_process";
import {lstatSync,mkdirSync,readdirSync,readFileSync,rmSync,writeFileSync} from "node:fs";
import {isAbsolute,join} from "node:path";
import {fileURLToPath,pathToFileURL} from "node:url";
import {ownRunTemporary} from '../gate/run-temporary-lifetime.ts';
import {finishRunTemporary} from '../gate/run-temporary.ts';
import {assertObservedGroupEmpty,ownedProcessGroup,waitForObservedGroupEmpty} from '../gate/process-group.ts';
import {randomUUID} from 'node:crypto';
import {durableRecord} from '../gate/durable-record.ts';
import {HOST_OBSERVATIONS} from '../gate/host-observations.ts';
import {acquireHostObservations} from '../gate/host-environment.ts';

export type CandidateCommand = {tree:string;run:string;owned:Record<string,string>;command:readonly string[];standalone?:boolean;discardTemporary?:boolean};
type LaunchRequest=CandidateCommand&{treeLock?:boolean;node?:string};
class CandidateEnvironmentContractError extends Error {}
type CandidateOptions={output?:number;treeLock?:number;supervisor?:readonly [string,...string[]]};
type AsyncCandidateOptions=CandidateOptions&{signal?:AbortSignal;cancelled?:()=>void;groupDirectory?:string;retainDrain?:true};
type RecordedOptions=Pick<AsyncCandidateOptions,'signal'|'cancelled'|'retainDrain'>&{groupDirectory:string;stopSignal?:'SIGKILL'};
export type CandidateResult={status:number|null;signal:NodeJS.Signals|null;stdout:string|null;stderr:string|null;error?:Error;cancelled?:boolean;
  /** Retained after cancellation until the directly acquired group is empty. */
  certifyDrain?:()=>Promise<void>};
const MAX_OUTPUT=1<<30;

/** Spawn facts are retained with the run for read-only restart certification.
 * Nothing in this reader can signal a process reconstructed from a receipt. */
type GroupReceipts = {
  stat(path:string):{isDirectory():boolean;isFile():boolean};
  list(path:string):string[];
  read(path:string, encoding:'utf8'):string;
  assertEmpty(value:unknown):void;
};
const liveGroupReceipts: GroupReceipts = {stat:lstatSync,list:readdirSync,read:readFileSync,assertEmpty:assertObservedGroupEmpty};
export function certifyCandidateGroups(directory:string,effects=liveGroupReceipts):void{
  let names:string[];
  try{
    if(!effects.stat(directory).isDirectory())throw Error(`candidate group receipts are not an owned directory: ${directory}`);
    names=effects.list(directory);
  }catch(error){if((error as NodeJS.ErrnoException).code==='ENOENT')return;throw error;}
  for(const name of names){
    // Publication completes before a payload receives its request. A crash
    // may leave durableRecord's unpublished temporary, which grants no work
    // and is neither interpreted as a fact nor removed by recovery.
    if(!name.endsWith('.json'))continue;
    if(!/^[0-9a-f-]{36}\.json$/.test(name))throw Error(`unrecognized candidate group receipt ${join(directory,name)}`);
    const file=join(directory,name);
    if(!effects.stat(file).isFile())throw Error(`candidate group receipt is not a regular file: ${file}`);
    effects.assertEmpty(JSON.parse(effects.read(file,'utf8')));
  }
}

function candidateLaunch(node:string,request:CandidateCommand,env:NodeJS.ProcessEnv,options:CandidateOptions){
  const output=options.output??'pipe',stdio:StdioOptions=['pipe',output,output,'pipe'];
  if(options.treeLock!==undefined)stdio.push('ignore','ignore','ignore','ignore',options.treeLock);
  const [program,...args]=[...(options.supervisor??[]),node,fileURLToPath(import.meta.url)];
  return {program:program!,args,options:{
    cwd:request.tree,env:options.treeLock!==undefined?{...env,NTS_GATE_LOCK_FD:'8'}:env,
    stdio,
  },input:JSON.stringify({...request,node,treeLock:options.treeLock!==undefined})};
}
type CandidateExitReceipt={signal:NodeJS.Signals|null;error:{message:string;code?:string}|null};
export const candidateExitReceipt=(output:string):CandidateExitReceipt=>JSON.parse(output) as CandidateExitReceipt;

function candidateReceipt<T extends {signal:NodeJS.Signals|null;error?:Error;output:readonly (string|null)[]}>(result:T):T{
  // Keep a killed/not-started command distinct from its ordinary nonzero exit.
  if(result.output?.[3]){
    const receipt=candidateExitReceipt(result.output[3]);
    result.signal??=receipt.signal;
    if(receipt.error)result.error=Object.assign(new Error(receipt.error.message),{code:receipt.error.code});
  }
  return result;
}

type AsyncCandidateEffects = {
  start: typeof spawn;
  group: typeof ownedProcessGroup;
  mkdir(path:string):void;
  receipt(path:string,value:unknown):void;
  remove(path:string):void;
  uuid():string;
};
const liveAsyncCandidate: AsyncCandidateEffects = {
  start: spawn, group: ownedProcessGroup, mkdir:path=>mkdirSync(path,{recursive:true}),
  receipt:durableRecord, remove:path=>rmSync(path,{force:true}), uuid:randomUUID,
};
type SyncCandidateStart = (program:string,args:readonly string[],options:SpawnSyncOptionsWithStringEncoding)=>SpawnSyncReturns<string>;

/** The caller supplies the already verified candidate Node, never PATH's node.
 * Synchronous full-check transaction contracts use this form. */
export function candidateCommand(node:string,request:CandidateCommand,env:NodeJS.ProcessEnv,options:CandidateOptions={},start:SyncCandidateStart=spawnSync){
  const launch=candidateLaunch(node,request,env,options);
  return candidateReceipt(start(launch.program,launch.args,{...launch.options,input:launch.input,encoding:'utf8',maxBuffer:MAX_OUTPUT}));
}

/** An owned sampler must keep receiving events while a candidate runs.
 * Retain the same wire protocol, output budget and killed-child receipt. */
export function candidateCommandAsync(node:string,request:CandidateCommand,env:NodeJS.ProcessEnv,options:AsyncCandidateOptions={},effects=liveAsyncCandidate):Promise<CandidateResult>{
  return recordedCommandAsync(candidateLaunch(node,request,env,options),request.command[0]!,
    {...options,groupDirectory:options.groupDirectory??join(request.run,'candidate-groups')},effects);
}

/** Payloads wait for the stdin request, granted only after their group's birth
 * is durable. A read-only observer can use the same owner without a candidate environment. */
export function recordedCommandAsync(launch:{program:string;args:string[];options:import('node:child_process').SpawnOptions;input:string},
  name:string,options:RecordedOptions,effects=liveAsyncCandidate):Promise<CandidateResult>{
  options.signal?.throwIfAborted();
  let stop=()=>{},certify=async()=>{},receipt:string|undefined,drained=false;
  const completed=new Promise<CandidateResult>(resolve=>{
    const child=effects.start(launch.program,launch.args,{...launch.options,detached:true});
    const captured:(Buffer[]|null)[]=child.stdio.map(stream=>stream?[]:null),sizes:number[]=[];
    let error:Error|undefined,overflow=false,cancelled=false,group:ReturnType<typeof ownedProcessGroup>;
    stop=()=>{
      if(cancelled)return;cancelled=true;
      try{group?.signal(options.stopSignal??'SIGTERM');}catch(cause){error??=cause as Error;}
      try{options.cancelled?.();}catch(cause){error??=cause as Error;}
    };
    certify=async()=>{
      if(drained)return;
      if(group&&options.stopSignal==='SIGKILL'&&cancelled)await waitForObservedGroupEmpty(group.observation);
      if(drained)return;
      group?.assertEmpty();if(receipt)effects.remove(receipt);drained=true;
    };
    child.on('error',cause=>{error??=cause;});
    for(const index of [1,2,3]){
      const stream=child.stdio[index];
      if(!stream||!('on' in stream))continue;
      stream.on('error',(cause:Error)=>{error??=cause;});
      stream.on('data',(part:Buffer)=>{
        sizes[index]=(sizes[index]??0)+part.length;
        if(sizes[index]!>MAX_OUTPUT){
          if(!overflow){overflow=true;error??=Object.assign(new Error('candidate output exceeded its capture budget'),{code:'ENOBUFS'});stop();}
          return;
        }
        captured[index]?.push(Buffer.from(part));
      });
    }
    child.on('close',(status,signal)=>{
      options.signal?.removeEventListener('abort',stop);
      const output=captured.map(parts=>parts?Buffer.concat(parts).toString('utf8'):null);
      try{resolve(candidateReceipt({status,signal,stdout:output[1]??null,stderr:output[2]??null,...(error?{error}:{}),...(cancelled?{cancelled:true}:{}),output}));}
      catch(cause){resolve({status,signal,stdout:output[1]??null,stderr:output[2]??null,error:cause as Error,...(cancelled?{cancelled:true}:{})});}
    });
    try{
      group=effects.group(child);
      if(group){
        const directory=options.groupDirectory;effects.mkdir(directory);
        receipt=join(directory,effects.uuid()+'.json');effects.receipt(receipt,group.observation);
      }
    }catch(cause){
      error??=cause as Error;
      // No request has reached the entry yet. A failed receipt publication
      // cannot leave an unrecorded payload running across a service restart.
      try{child.kill('SIGKILL');}catch(cleanup){error=new AggregateError([error,cleanup],'candidate group receipt and entry cleanup failed');}
    }
    options.signal?.addEventListener('abort',stop,{once:true});
    if(options.signal?.aborted)stop();
    child.stdin!.on('error',cause=>{error??=cause;});
    if(group&&!error&&!cancelled)child.stdin!.end(launch.input);
    else child.stdin!.destroy();
  });
  const unregister=registerCommandCloser('candidate command '+name,{cancel:()=>stop(),close:async()=>{await completed;await certify();}});
  return completed.then(async result=>{
    const certifyDrain=async()=>{await certify();unregister();};
    if(!options.retainDrain){await certifyDrain();return result;}
    return {...result,certifyDrain};
  });
}

type Factory = typeof import('../gate/canonical-environment.ts').gateEnvironment;
type CandidatePlan = Omit<ReturnType<Factory>,'observations'> & Partial<Pick<ReturnType<Factory>,'observations'>>;
type CandidateFactory = (...args:Parameters<Factory>)=>CandidatePlan;
type PayloadEffects = {
  load(module:string):Promise<{gateEnvironment?:CandidateFactory}>;
  acquire:typeof acquireHostObservations;
  ownTemporary:(...args:Parameters<typeof ownRunTemporary>)=>{close(green:boolean):unknown};
  finishTemporary:typeof finishRunTemporary;
  start(command:string,args:readonly string[],options:import("node:child_process").SpawnOptions):Pick<ChildProcess,'on'|'once'>;
  receipt(value:CandidateExitReceipt):void;
  interruption?():CommandSignal|undefined;
};
const livePayloadEffects:PayloadEffects={
  load:module=>import(pathToFileURL(module).href), acquire:acquireHostObservations,
  ownTemporary:ownRunTemporary, finishTemporary:finishRunTemporary,
  start:(command,args,options)=>spawn(command,args,options),receipt:value=>writeFileSync(3,JSON.stringify(value)),
};

async function launch(request:LaunchRequest,env:NodeJS.ProcessEnv,effects:PayloadEffects):Promise<number>{
  if(!isAbsolute(request.tree)||!isAbsolute(request.run)||!request.command.length||
    request.command.some(value=>typeof value!=='string')||!request.owned||Object.values(request.owned).some(value=>typeof value!=='string')||
    request.node!==undefined&&(typeof request.node!=='string'||!isAbsolute(request.node)))throw Error('invalid candidate command request');
  const module=join(request.tree,'tooling/gate/canonical-environment.ts');
  let candidate:{gateEnvironment?:CandidateFactory};
  try{
    candidate=await effects.load(module);
    if(typeof candidate.gateEnvironment!=='function')throw Error('gateEnvironment is not exported');
  }catch(error){throw new CandidateEnvironmentContractError(`candidate environment contract: ${module} must export gateEnvironment: ${String(error)}`);}
  // A downlevel factory cannot return the in-process observation field. The
  // launcher still owns its exact resource packet before that factory allocates.
  const acquired=effects.acquire(env,request.owned);
  const planned=candidate.gateEnvironment(env,{run:request.run,owned:request.owned,oracleRoot:request.tree,standalone:request.standalone,node:request.node});
  let observations=acquired.observations;
  let lifetime:ReturnType<PayloadEffects["ownTemporary"]>|undefined,green=false;
  let temporaryFinished=false;
  const finishTemporary=()=>{
    if(temporaryFinished)return;temporaryFinished=true;
    if(lifetime)lifetime.close(green);
    else if(request.discardTemporary)effects.finishTemporary(planned.temporary,planned.env.HOME!,true,{host:observations});
  };
  try{
    if(planned.temporary.creation)lifetime=effects.ownTemporary(planned.temporary,{...planned.env,[HOST_OBSERVATIONS]:acquired.descriptor},observations);
    if(planned.env[HOST_OBSERVATIONS]!==acquired.descriptor)throw Error('candidate environment changed the owned host observation descriptor: '+HOST_OBSERVATIONS);
    observations=planned.observations??acquired.observations;
    const child=effects.start(request.command[0]!,request.command.slice(1),{cwd:request.tree,env:planned.env,
      stdio:request.treeLock?['inherit','inherit','inherit','ignore','ignore','ignore','ignore','ignore',8]:'inherit'});
    let error:Error|undefined;
    const closed=new Promise<{status:number|null;signal:NodeJS.Signals|null}>(resolve=>{
      child.on('error',cause=>{error=cause;});child.once('close',(status,signal)=>resolve({status,signal}));
    });
    // The caller signals the whole acquired group once. This entry joins its
    // child instead of forwarding another signal or exiting ahead of it.
    const unregister=registerCommandCloser('candidate payload',{close:async()=>{await closed;}});
    const result=await closed;unregister();
    const signal=effects.interruption?.()??result.signal;
    green=result.status===0&&!signal&&!error;
    finishTemporary();
    effects.receipt({signal,error:error?{message:error.message,code:(error as NodeJS.ErrnoException).code}:null});
    return result.status??1;
  }finally{
    // Recorder evidence lives in its own run files, as before. Its run-owned
    // scratch is discarded even when recording refuses or cannot start.
    finishTemporary();
  }
}

/** Run the candidate-side wire request, retaining a receipt for instrument failures. */
export async function candidateEntry(read:()=>string,env:NodeJS.ProcessEnv,report:(line:string)=>void,effects=livePayloadEffects):Promise<number>{
  try{return await launch(JSON.parse(read()),env,effects);}
  catch(error){
    report(`candidate environment: ${String(error)}`);
    if(!(error instanceof CandidateEnvironmentContractError))effects.receipt({signal:null,error:{message:String(error)}});
    return 2;
  }
}

runAsCommand(import.meta.url,async()=>{
  let observed:CommandSignal|undefined,receipt:CandidateExitReceipt|undefined;
  // This is acquired before the payload and its resources, so the final
  // receipt is sent after they drain. Include signals handled by this entry.
  registerCommandCloser('candidate exit receipt',{
    cancel:reason=>{if(reason.kind==='signal')observed=reason.signal;},
    close:({reason})=>{
      const signal=reason.kind==='signal'?reason.signal:receipt?.signal??null;
      if(receipt||signal)livePayloadEffects.receipt({signal,error:receipt?.error??null});
    },
  });
  process.exitCode=await candidateEntry(()=>readFileSync(0,'utf8'),process.env,line=>console.error(line),{
    ...livePayloadEffects,receipt:value=>{receipt=value;},interruption:()=>observed,
  });
});
