// Exclusive worker phases. Child CPU is added only from that child's wait4.
// A clock/CPU observation is replaceable as a whole in arithmetic controls.
import {execFileSync,spawnSync,type ExecFileSyncOptionsWithStringEncoding,type SpawnSyncOptionsWithStringEncoding,type SpawnSyncReturns} from 'node:child_process';
import {join} from 'node:path';
import {randomUUID} from 'node:crypto';
import {appendFileSync,existsSync} from 'node:fs';
import {hostObservations} from '../gate/host-observations.ts';
import {observeChild,observedSpawnSync,type ChildObserver,type ChildUsage} from '../gate/child-rusage.ts';
import {activeCommand,type ActiveOptions,type ActiveResult} from '../gate/active-process.ts';

export type WorkerPhase='materialization'|'host_compile_link'|'execution'|'comparison';
export const CENSUS_PHASE_STEPS=new Set(['typescript-c','typescript-llvm','typescript-jvm','test262-cases','test262-builtins-cases','test262-rest-cases','test262-jvm','test262-llvm',
  'test262-census-c','test262-census-llvm','test262-census-jvm']);
export type PhaseCost={phase:WorkerPhase;wall_s:number;self_cpu_s:number;child_cpu_s:number;counter_observations:number};
export type CensusPhaseFrame={version:1;project:string;backend:string;step:string;compiler_observations:string[];phases:PhaseCost[];unmeasured:string[]};
export type PhaseSample={wall:number;user:number;sys:number};
export type PhaseClock=()=>PhaseSample;

export function readCensusPhaseFrame(value:unknown):CensusPhaseFrame{
  const row=value as CensusPhaseFrame;
  if(!row||row.version!==1||!['project','backend','step'].every(key=>typeof (row as unknown as Record<string,unknown>)[key]==='string')
    ||!Array.isArray(row.compiler_observations)||row.compiler_observations.some(id=>typeof id!=='string'||!id)
    ||!Array.isArray(row.unmeasured)||row.unmeasured.some(error=>typeof error!=='string')||!Array.isArray(row.phases)
    ||row.phases.some(phase=>!phase||!['materialization','host_compile_link','execution','comparison'].includes(phase.phase)
      ||![phase.wall_s,phase.self_cpu_s,phase.child_cpu_s].every(value=>typeof value==='number'&&Number.isFinite(value)&&value>=0)
      ||!Number.isSafeInteger(phase.counter_observations)||phase.counter_observations<0))
    throw Error('invalid census phase frame');
  return row;
}

export function recordCensusPhaseFrame(value:unknown,env:NodeJS.ProcessEnv=process.env):void{
  if(!env.NTS_GATE_CASE_COSTS_DIR)return;
  try{
    const frame=readCensusPhaseFrame(value);
    appendFileSync(join(env.NTS_GATE_CASE_COSTS_DIR,`census-${process.pid}.jsonl`),JSON.stringify(frame)+'\n');
  }catch{/* Missing telemetry is reported by the summary, never a program verdict. */}
}

export class CensusPhaseCosts {
  readonly frame:CensusPhaseFrame;
  #clock:PhaseClock;
  #observer:ChildObserver|undefined;
  #current:WorkerPhase|undefined;
  #last:PhaseSample|undefined;
  constructor(project:string,backend:string,step:string,clock:PhaseClock,observer?:ChildObserver){
    this.frame={version:1,project,backend,step,compiler_observations:[],phases:[],unmeasured:[]};this.#clock=clock;this.#observer=observer;
  }
  #row(phase:WorkerPhase):PhaseCost{
    let row=this.frame.phases.find(row=>row.phase===phase);
    if(!row){row={phase,wall_s:0,self_cpu_s:0,child_cpu_s:0,counter_observations:0};this.frame.phases.push(row);}
    return row;
  }
  #advance():void{
    let now:PhaseSample;
    try{now=this.#clock();}
    catch(error){this.frame.unmeasured.push(`worker phase observation unavailable: ${String(error)}`);this.#last=undefined;return;}
    if(![now.wall,now.user,now.sys].every(value=>Number.isFinite(value)&&value>=0)){
      this.frame.unmeasured.push('worker phase clock or CPU is invalid');this.#last=undefined;return;
    }
    if(this.#current&&this.#last){
      const row=this.#row(this.#current),wall=now.wall-this.#last.wall,user=now.user-this.#last.user,sys=now.sys-this.#last.sys,cpu=user+sys;
      if(wall<0||user<0||sys<0||![wall,cpu].every(Number.isFinite)){
        this.frame.unmeasured.push('worker phase clock or CPU moved backwards');this.#last=undefined;return;
      }
      else{row.wall_s+=wall;row.self_cpu_s+=cpu;row.counter_observations++;}
    }
    this.#last=now;
  }
  span(phase:WorkerPhase):()=>void{
    this.#advance();const previous=this.#current;this.#current=phase;this.#row(phase);
    return ()=>{this.#advance();this.#current=previous;};
  }
  measure<T>(phase:WorkerPhase,work:()=>T):T{
    const close=this.span(phase);try{return work();}finally{close();}
  }
  async measureAsync<T>(phase:WorkerPhase,work:()=>Promise<T>):Promise<T>{
    const close=this.span(phase);try{return await work();}finally{close();}
  }
  finish():CensusPhaseFrame{this.#advance();this.#current=undefined;return this.frame;}
  compilerEnvironment():NodeJS.ProcessEnv{
    const id=randomUUID();this.frame.compiler_observations.push(id);return {NTS_GATE_COMPILER_OBSERVATION:id};
  }
  #recordChild=(command:string,usage:ChildUsage|undefined,error?:string):void=>{
    if(!usage||!this.#current){this.frame.unmeasured.push(error??`child outside a phase: ${command}`);return;}
    const row=this.#row(this.#current);row.child_cpu_s+=usage.user_s+usage.sys_s;row.counter_observations++;
  };
  spawn(command:string,args:readonly string[],options:SpawnSyncOptionsWithStringEncoding):SpawnSyncReturns<string>{
    if(!this.#observer){this.frame.unmeasured.push(`wait4 observer missing: ${command}`);return spawnSync(command,[...args],options);}
    return observedSpawnSync(command,args,options,this.#observer,(usage,error)=>this.#recordChild(command,usage,error));
  }
  async run(command:string,args:readonly string[],options:ActiveOptions):Promise<ActiveResult>{
    if(!this.#observer){
      this.frame.unmeasured.push(`wait4 observer missing: ${command}`);
      return activeCommand(command,args,options);
    }
    const child=observeChild(command,args,this.#observer,(usage,error)=>this.#recordChild(command,usage,error));
    let result:ActiveResult,observation:ReturnType<typeof child.finish>;
    try{result=await activeCommand(child.command,child.args,{...options,drainOnBound:true});}
    finally{observation=child.finish();}
    if(result.timeout||result.hung||result.runaway||result.error||result.signal)return result;
    if(observation.fallback)return activeCommand(command,args,options);
    return observation.error?{...result,error:observation.error,status:null}:result;
  }
  exec(command:string,args:readonly string[],options:ExecFileSyncOptionsWithStringEncoding):string{
    if(!this.#observer){this.frame.unmeasured.push(`wait4 observer missing: ${command}`);return execFileSync(command,[...args],options);}
    const result=this.spawn(command,args,{...options,encoding:options.encoding??'utf8'});
    if(result.error)throw Object.assign(result.error,result);
    if(result.status!==0)throw Object.assign(Error(`Command failed: ${command} ${args.join(' ')}\n${result.stderr??''}`),result);
    return result.stdout;
  }
}

export function censusPhaseCosts(project:string,backend:string,env:NodeJS.ProcessEnv=process.env):CensusPhaseCosts|undefined{
  const directory=env.NTS_GATE_CASE_COSTS_DIR,step=env.NTS_GATE_STEP;
  if(!directory||!step||!CENSUS_PHASE_STEPS.has(step))return;
  let clock:PhaseClock;
  try{
    const host=hostObservations(env);
    clock=()=>{const cpu=host.ownCpu();return {wall:host.now()/1000,user:cpu.userUsec/1e6,sys:cpu.systemUsec/1e6};};
  }catch(error){clock=()=>{throw error;};}
  return new CensusPhaseCosts(project,backend,step,clock,existsSync(join(directory,'phase-child'))?{directory,binary:join(directory,'phase-child')}:undefined);
}
