import {join} from 'node:path';
import {readFileSync} from 'node:fs';
import {registerCommandCloser} from '../differential/command-entry/main.ts';
import {assignOwnedValues} from './environment-values.ts';
import {hostObservations} from './host-observations.ts';
import {requireOwnUnit,startBoundSlice,stepWorkersSlice} from './scopes/bound-slice.ts';
import {childSlice,stopToolingSlice,toolingSlice,unitComponent} from './tooling-slice.ts';
import {durableRecord} from './durable-record.ts';
import {STEP_CPU_MEASURE} from './step-time.ts';
import {gateCpus,gateScope,inheritedCpus,scopeArgs} from './affinity.ts';
import {priorityOf} from './ranks.ts';
import type {RustTestObservation,RustTestSample} from './step-scheduling.ts';

const file=(run:string)=>join(run,'rust-test-units.json');
export const RUST_TEST_PEAK_MEASURE='cgroup-memory-peak-v1';

export function writeRustTestObservations(run:string,observation:RustTestObservation):void{
  durableRecord(file(run),{version:1,cpu_measure:STEP_CPU_MEASURE,peak_measure:RUST_TEST_PEAK_MEASURE,...observation});
}

export function readRustTestObservations(run:string):RustTestObservation|undefined{
  try{
    const row=JSON.parse(readFileSync(file(run),'utf8')) as RustTestObservation & {version:number;cpu_measure:string;peak_measure:string};
    if(row.version===1&&row.cpu_measure===STEP_CPU_MEASURE&&row.peak_measure===RUST_TEST_PEAK_MEASURE&&Array.isArray(row.units))
      return {units:row.units,width:row.width};
  }catch{ /* Scheduling history is optional. */ }
  return undefined;
}

/** A retained slice measures the replay's complete tree, including tools and
 * scoped descendants. The launcher and its cleanup stay outside that slice. */
export function rustTestCommands(enabled:boolean){
  const step=enabled?toolingSlice():undefined;
  const cpus=step?gateCpus(inheritedCpus()):undefined;
  const rank=step?priorityOf():undefined;
  let affinity:ReturnType<typeof gateScope>|undefined;
  return (name:string,command:string,args:readonly string[],environment:NodeJS.ProcessEnv)=>{
    if(!step||!cpus||!rank)return {command,args:[...args],env:environment,finish:():RustTestSample|undefined=>undefined};
    const slice=childSlice(stepWorkersSlice(step),unitComponent('c'));
    const owner=requireOwnUnit();
    const group=startBoundSlice(slice,owner);
    const close=()=>stopToolingSlice(slice);
    const unregister=registerCommandCloser(`Rust test measurement ${name}`,{close});
    const placement={rank,env:{NTS_TOOLING_SLICE:slice},parentGroup:group};
    // The measurement slices have the same parent. Probe the destination once.
    affinity??=gateScope(cpus,placement);
    const host=hostObservations(),retained=host.acquireCgroup(group),before=host.cgroupCpu(group).usageUsec;
    const env={...environment};
    assignOwnedValues(env,{NTS_TOOLING_SLICE:slice});
    const launch=scopeArgs(affinity.kind==='scope'?cpus:undefined,placement,owner);
    return {command:'systemd-run',args:[...launch,'taskset','-c',cpus,command,...args],env,
      finish(passed:boolean):RustTestSample|undefined{
        try{
          if(!passed)return undefined;
          const population=host.cgroupPopulation(group,retained.inode);
          if(population.unnamed||population.pids.length)return undefined;
          const cpu=(host.cgroupCpu(group).usageUsec-before)/1e6;
          const peak=host.cgroupMemoryPeak(group,retained.inode);
          return {name,cpu,peak};
        }finally{close();unregister();}
      }};
  };
}
