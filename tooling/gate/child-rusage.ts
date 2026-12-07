// The command's waited rusage, not the observer's CPU or a sampled process tree.
import {spawnSync,type SpawnSyncOptionsWithStringEncoding,type SpawnSyncReturns} from 'node:child_process';
import {readFileSync,rmSync} from 'node:fs';
import {join} from 'node:path';
import {fileURLToPath} from 'node:url';
import {getSystemErrorName} from 'node:util';
import {infrastructureProbe} from './infrastructure-probe.ts';

import {readChildUsage,type ChildUsage} from './child-usage.ts';
export {readChildUsage,type ChildUsage} from './child-usage.ts';
export type ChildObserver={binary:string;directory:string};
let ordinal=0;

export function prepareChildObserver(directory:string,env:NodeJS.ProcessEnv):{observer?:ChildObserver;error?:string}{
  const binary=join(directory,'phase-child');
  try{
    const built=infrastructureProbe({purpose:'build the waited-child phase observer',command:'cc',args:['-O2','-std=c11','-Wall','-Wextra','-Werror',fileURLToPath(new URL('./phase-child.c',import.meta.url)),'-o',binary],env});
    return built.status===0?{observer:{binary,directory}}:{error:`phase observer could not be built: ${built.stderr||built.status}`};
  }catch(error){return {error:`phase observer could not be built: ${String(error)}`};}
}


export function observeChild(command:string,args:readonly string[],observer:ChildObserver,
  record:(usage:ChildUsage|undefined,error?:string)=>void){
  const report=join(observer.directory,`child-${process.pid}-${ordinal++}.json`);
  const finish=()=>{
    let usage:ChildUsage;
    try{usage=readChildUsage(JSON.parse(readFileSync(report,'utf8')));}
    catch(error){record(undefined,String(error));return {};}
    finally{try{rmSync(report,{force:true});}catch(error){record(undefined,`removing child observation: ${String(error)}`);}}
    // execvp (and Node) can run executable text through its shell fallback;
    // posix_spawnp deliberately has no such contract. Only a proven no-entry
    // refusal may delegate once. Keep that child's CPU unknown, not zero.
    const code=usage.exec_errno?getSystemErrorName(-usage.exec_errno):undefined;
    if(usage.pid===0&&code==='ENOEXEC'){
      record(undefined,'phase observation: ENOEXEC before entry; ordinary launch retained without waited rusage');
      return {fallback:true};
    }
    record(usage);
    const error=code===undefined?undefined:Object.assign(Error(`spawn ${command} ${code}`),
      {code,errno:-usage.exec_errno,path:command,spawnargs:[...args]});
    return {usage,error};
  };
  return {command:observer.binary,args:[report,'--',command,...args],finish};
}

export function observedSpawnSync(command:string,args:readonly string[],options:SpawnSyncOptionsWithStringEncoding,
  observer:ChildObserver,record:(usage:ChildUsage|undefined,error?:string)=>void):SpawnSyncReturns<string>{
  const child=observeChild(command,args,observer,record);
  const result=spawnSync(child.command,child.args,options);
  const {usage,fallback,error}=child.finish();
  if(fallback)return spawnSync(command,[...args],options);
  if(usage){
    result.pid=usage.pid;
    if(error){
      result.error=error;
      result.status=null;result.signal=null;
    }
  }
  return result;
}
