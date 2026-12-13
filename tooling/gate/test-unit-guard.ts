import {readFileSync,readdirSync} from 'node:fs';
import {readProcessStat,readTaskStats,processEntryGone} from '../differential/process-stat/main.ts';
import {CgroupDeparted,hostObservations} from './host-observations.ts';
import {acquireCgroup,cgroupIdentity,observeOwnedCgroup,populated} from './scopes/step-scope.ts';
import {TEST_HANG_MS} from './test-wait.ts';

// An entire fixture may drive several nested tools. Five core-minutes leave
// room for that work while bounding a runaway even when it keeps making noise.
export const TEST_UNIT_CPU_SECONDS=300;
const UNINTERRUPTIBLE_WINDOWS=2;

export type UnitWork={cpuUsec:number;pressureUsec:number;runnable:boolean;blocked:readonly string[]};
export class TestUnitBudget {
  private readonly cpuSeconds:number;
  private readonly idleMs:number;
  private lastProgress:number;
  private cpu=0;
  private pressure=0;
  private output=0;
  private blockedSince:number|undefined;
  constructor(cpuSeconds:number,started:number,idleMs=TEST_HANG_MS){
    if(!Number.isFinite(cpuSeconds)||cpuSeconds<=0)throw Error('fixture unit CPU allowance must be positive');
    this.cpuSeconds=cpuSeconds;
    this.idleMs=idleMs;
    this.lastProgress=started;
  }
  cpuLimit(cpuUsec:number):string|undefined{
    if(cpuUsec<this.cpu)throw Error('unit cgroup CPU counters moved backwards');
    return cpuUsec>=this.cpuSeconds*1e6
      ?`aggregate CPU bound of ${this.cpuSeconds} CPU seconds exceeded (${(cpuUsec/1e6).toFixed(3)} CPU seconds used)`:undefined;
  }
  sample(now:number,output:number,work:UnitWork|undefined,launchProgress=false):string|undefined{
    if(work){
      if(work.pressureUsec<this.pressure)throw Error('unit cgroup CPU counters moved backwards');
      const limit=this.cpuLimit(work.cpuUsec);
      if(limit)return limit;
    }
    const running=work!==undefined&&(work.cpuUsec>this.cpu||work.pressureUsec>this.pressure||work.runnable);
    if(running||output!==this.output||launchProgress){
      this.lastProgress=now;
      this.blockedSince=undefined;
    }
    this.output=output;
    if(work){
      this.cpu=work.cpuUsec;
      this.pressure=work.pressureUsec;
    }
    if(work?.blocked.length&&!running){
      this.blockedSince??=this.lastProgress;
      if(now-this.blockedSince>=this.idleMs*UNINTERRUPTIBLE_WINDOWS)
        return `stuck uninterruptible for ${this.idleMs*UNINTERRUPTIBLE_WINDOWS} ms (${work.blocked.join(', ')})`;
    }else{
      this.blockedSince=undefined;
      if(now-this.lastProgress>=this.idleMs)return `no progress for ${this.idleMs} ms`;
    }
    return undefined;
  }
}

export type UnitState={loadState:string;activeState:string;group:string;subState?:string};
const observedHost=()=>hostObservations({});
export const fixtureUnitNow=()=>observedHost().now();

type UnitProcessReaders={
  tasks:(pid:number)=>number[];
  states:(pid:number,tids:readonly number[])=>Iterable<readonly [number,{state:string}]>;
  waitChannel:(pid:number,tid:number)=>string;
};
const liveUnitProcesses:UnitProcessReaders={
  tasks:pid=>readdirSync(`/proc/${pid}/task`).map(Number),
  states:readTaskStats,
  waitChannel:(pid,tid)=>readFileSync(`/proc/${pid}/task/${tid}/wchan`,'utf8').trim(),
};

export function fixtureUnitThreadActivity(pids:readonly number[],readers=liveUnitProcesses):Pick<UnitWork,'runnable'|'blocked'>{
  let runnable=false;
  const blocked:string[]=[];
  for(const pid of pids){
    let tids:number[];
    try {tids=readers.tasks(pid);}
    catch(error){
      if(processEntryGone(error))continue;
      throw Error(`cannot list /proc/${pid}/task: ${String(error)}`,{cause:error});
    }
    for(const [tid,{state}] of readers.states(pid,tids)){
      if(state==='R')runnable=true;
      if(state!=='D')continue;
      let wchan='';
      try {wchan=readers.waitChannel(pid,tid);}
      catch { /* wchan is optional diagnostic evidence */ }
      blocked.push(`PID ${pid}${tid===pid?'':` thread ${tid}`}${wchan&&wchan!=='0'?` wchan ${wchan}`:''}`);
    }
  }
  return {runnable,blocked};
}

type CgroupIdentity=ReturnType<typeof acquireCgroup>;
type UnitObservationEffects={
  identity:()=>CgroupIdentity|undefined;
  populated:()=>0|1;
  work:(acquired:CgroupIdentity)=>UnitWork;
};
class UnitCgroupSettling extends Error {}

function liveUnitEffects(group:string):UnitObservationEffects{
  const host=observedHost();
  return {
    identity:()=>cgroupIdentity(group),
    populated:()=>populated(group),
    work:acquired=>{
      const {cpu,pressure}=host.cgroupCpuSample(group,acquired.inode);
      const activity=fixtureUnitThreadActivity(host.cgroupMembers(group,acquired.inode));
      return {cpuUsec:cpu.usageUsec,pressureUsec:pressure.resources.cpu.full.totalUsec,...activity};
    },
  };
}

// This adapter observes the real kernel ownership of the test unit itself.
// The payload's synthetic host observations remain private to its verdict.
export function fixtureUnitObservation(unit:string,group:string,manager:()=>UnitState,effects?:UnitObservationEffects){
  if(!group.startsWith('/')||group.split('/').at(-1)!==unit)throw Error(`unexpected cgroup ${group} for ${unit}`);
  const reading=effects??liveUnitEffects(group);
  const acquired=reading.identity();
  if(!acquired)return;
  const observe=()=>observeOwnedCgroup(`fixture unit ${unit} cgroup`,acquired,{
    identity:reading.identity,
    populated:reading.populated,
    manager:()=>{
      const state=manager();
      // The service can drop its empty cgroup before systemd-run gets its
      // exit. These manager states supply no work to the inactivity guard.
      const handingOff=state.activeState==='failed'||state.activeState==='deactivating'||
        state.activeState==='active'&&state.subState==='exited';
      if(state.loadState==='loaded'&&(!state.group||state.group===group)&&handingOff)throw new UnitCgroupSettling();
      return state;
    },
  });
  return {
    sample():UnitWork|undefined{
      try{
        if(observe().state==='departed')return;
        try{
          const work=reading.work(acquired);
          if(observe().state==='departed')return;
          return work;
        }catch(error){
          if(error instanceof CgroupDeparted&&error.group===group&&observe().state==='departed')return;
          throw error;
        }
      }catch(error){
        if(error instanceof UnitCgroupSettling)return;
        throw error;
      }
    },
  };
}

export function fixtureLauncherCpu(pid:number|undefined):{cpu:number;runnable:boolean}{
  const reading=pid===undefined?undefined:readProcessStat(pid);
  return {cpu:reading?.own??0,runnable:reading?.state==='R'};
}
