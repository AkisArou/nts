import assert from "node:assert/strict";
import { test } from "node:test";
import { registerHooks } from "node:module";
import { gateCpus, inheritedCpus } from "../affinity.ts";
import { acquireCgroup,sliceStop,waitForEmptyCgroup,observeOwnedCgroup } from "./step-scope.ts";
import {readLimits} from './memory-limits.ts';

test('a changed sibling bound produces one manager write and equal requests produce none',async()=>{
  const monitorURL='data:text/javascript,'+encodeURIComponent(`
    import {spawn as realSpawn} from 'node:child_process';
    export {spawnSync} from 'node:child_process';
    export const writes=[];
    export function spawn(command,args,options){writes.push([command,[...args]]);return realSpawn(command,args,options);}
  `);
  const query=new URL('./step-scope.ts?bound-write-control',import.meta.url).href;
  const hooks=registerHooks({resolve(specifier,context,next){
    if(context.parentURL===query&&specifier==='node:child_process')return {url:monitorURL,shortCircuit:true};
    return next(specifier,context);
  }});
  try{
    const monitor=await import(monitorURL),{GateScopes}=await import(query);
    const owner=new GateScopes(process.env,{rank:"agent"}),step=owner.step({max:128*2**20});
    try{
      await step.caseLimit(256*2**20);
      assert.deepEqual(monitor.writes,[['systemctl',['--user','set-property','--runtime',step.workerSlice,'MemoryMax='+256*2**20]]]);
      assert.equal(readLimits(step.supervisorGroup).max,128*2**20);assert.equal(readLimits(step.workerGroup).max,256*2**20);
      await step.caseLimit(256*2**20);assert.equal(monitor.writes.length,1,'equal caps start no process');
      await step.limit({max:256*2**20});
      assert.deepEqual(monitor.writes[1],['systemctl',['--user','set-property','--runtime',step.supervisorSlice,'MemoryMax='+256*2**20]]);
      assert.equal(monitor.writes.length,2,'the unchanged worker sibling is not rewritten');
      assert.equal(readLimits(step.supervisorGroup).max,256*2**20);assert.equal(readLimits(step.workerGroup).max,256*2**20);
    }finally{await step.drain();owner.close();}
  }finally{hooks.deregister();}
});

test("a cgroup drain requires an observed populated zero", async () => {
  const states = [1, 1, 0] as const;
  let reads = 0, waits = 0;
  await waitForEmptyCgroup(() => states[reads++]!, { now: () => 0, wait: async () => { waits++; } });
  assert.equal(reads, 3); assert.equal(waits, 2);
});

test("a cleanup deadline and a failed cgroup read cannot become a drain proof", async () => {
  let tick = 0;
  await assert.rejects(waitForEmptyCgroup(() => 1, { now: () => 30_001 * tick++, wait: async () => {} }), /cgroup drain timed out/);
  await assert.rejects(waitForEmptyCgroup(() => { throw new Error("cgroup observation lost"); }), /cgroup observation lost/);
});

test('owned root departure needs the acquired identity, inactive manager and absent path',()=>{
  const own={group:'/owned/root.slice',device:'28',inode:'123'};
  const manager={loadState:'loaded',activeState:'inactive',group:''};
  assert.deepEqual(observeOwnedCgroup('gate root',own,{identity:()=>({...own}),populated:()=>0,manager:()=>{throw Error('present root needs no manager fallback');}}),{state:'present',populated:0});
  assert.deepEqual(observeOwnedCgroup('gate root',own,{identity:()=>({...own}),populated:()=>1,manager:()=>manager}),{state:'present',populated:1});
  for(const loadState of ['loaded','not-found'])assert.deepEqual(observeOwnedCgroup('gate root',own,{identity:()=>undefined,populated:()=>{throw Error('absent root supplies no populated zero');},manager:()=>({...manager,loadState})}),{state:'departed'});
  let reads=0;
  assert.deepEqual(observeOwnedCgroup('gate root',own,{identity:()=>reads++===0?own:undefined,populated:()=>{throw Object.assign(Error('removed during events read'),{code:'ENOENT'});},manager:()=>manager}),{state:'departed'});
  assert.throws(()=>observeOwnedCgroup('gate root',own,{identity:()=>({...own,inode:'456'}),populated:()=>0,manager:()=>manager}),/identity changed/);
  for(const activeState of ['active','activating','deactivating','failed',''])assert.throws(()=>observeOwnedCgroup('gate root',own,{identity:()=>undefined,populated:()=>0,manager:()=>({...manager,activeState})}),/remains live or unknown/);
  assert.throws(()=>observeOwnedCgroup('gate root',own,{identity:()=>undefined,populated:()=>0,manager:()=>({...manager,group:'/foreign/root.slice'})}),/manager changed groups/);
  const denied=Object.assign(Error('events unreadable'),{code:'EACCES'});
  assert.throws(()=>observeOwnedCgroup('gate root',own,{identity:()=>own,populated:()=>{throw denied;},manager:()=>manager}),error=>error===denied);
  const missing=Object.assign(Error('events missing inside live root'),{code:'ENOENT'});
  assert.throws(()=>observeOwnedCgroup('gate root',own,{identity:()=>own,populated:()=>{throw missing;},manager:()=>manager}),error=>error===missing);
  reads=0;assert.throws(()=>observeOwnedCgroup('gate root',own,{identity:()=>reads++===0?undefined:own,populated:()=>0,manager:()=>manager}),/reappeared/);
  reads=0;assert.throws(()=>observeOwnedCgroup('gate root',own,{identity:()=>reads++===0?own:{...own,inode:'456'},populated:()=>0,manager:()=>manager}),/identity changed/);
});

test('a departed step cgroup needs its acquired identity: a re-created slice or a path never seen is no departure',()=>{
  const own={group:'/owned/root-rstep.slice',device:'28',inode:'123'};
  const manager={loadState:'not-found',activeState:'inactive',group:''};
  assert.deepEqual(observeOwnedCgroup('step cgroup',own,{identity:()=>undefined,populated:()=>{throw Error('no populated read once gone');},manager:()=>manager}),{state:'departed'});
  // The same name made again by the manager is another cgroup: a new inode.
  assert.throws(()=>observeOwnedCgroup('step cgroup',own,{identity:()=>({...own,inode:'124'}),populated:()=>0,manager:()=>manager}),/^Error: step cgroup identity changed$/);
  let reads=0;
  assert.throws(()=>observeOwnedCgroup('step cgroup',own,{identity:()=>reads++===0?undefined:{...own,inode:'124'},populated:()=>0,manager:()=>manager}),/step cgroup identity changed/);
  assert.throws(()=>observeOwnedCgroup('step cgroup',own,{identity:()=>undefined,populated:()=>0,manager:()=>({...manager,loadState:'loaded',activeState:'active',group:own.group})}),/step cgroup path is missing while its unit remains live or unknown/);
  // Only a path seen present is acquired; one never present fails to acquire.
  assert.throws(()=>acquireCgroup('/nts-never-created-'+process.pid+'.slice'),(error:NodeJS.ErrnoException)=>error.code==='ENOENT');
});

test('a run root is stopping only when the manager says so: inactive, deactivating or a queued stop job',()=>{
  const slice='nts-ragentjob-rroot.slice',state=(loadState:string,activeState:string)=>()=>({loadState,activeState,group:''});
  const none=()=>'',job=(unit:string,type:string)=>()=>`17 ${unit} ${type} waiting`;
  assert.equal(sliceStop(slice,state('loaded','inactive'),none),'stopped');
  assert.equal(sliceStop(slice,state('not-found','inactive'),none),'stopped');
  assert.equal(sliceStop(slice,state('loaded','deactivating'),none),'stopping');
  assert.equal(sliceStop(slice,state('loaded','active'),job(slice,'stop')),'stopping');
  assert.equal(sliceStop(slice,state('loaded','active'),none),undefined);
  assert.equal(sliceStop(slice,state('loaded','active'),job(slice,'start')),undefined);
  assert.equal(sliceStop(slice,state('loaded','active'),job('nts-ragentjob-rother.slice','stop')),undefined);
  assert.equal(sliceStop(slice,state('loaded','failed'),none),undefined);
});

test("a delegated cpuset is applied to the owned scope without creating a sibling scope", async () => {
  const cpus = gateCpus(inheritedCpus());
  const hooks = registerHooks({ resolve(specifier, context, next) {
    if (context.parentURL?.endsWith("step-scope.ts?ceiling-control") && specifier === "../affinity.ts") return {
      url: `data:text/javascript,${encodeURIComponent(`export const gateCpus=()=>${JSON.stringify(cpus)},inheritedCpus=()=>${JSON.stringify(cpus)},gateScope=()=>({kind:'scope'});`)}`, shortCircuit: true,
    };
    return next(specifier, context);
  } });
  try {
    const { GateScopes } = await import(new URL("./step-scope.ts?ceiling-control", import.meta.url).href);
    const owner = new GateScopes(process.env,{rank:"agent"}), step = owner.step({ max: 2 ** 31 });
    try {
      const launch = step.command("/bin/true", []);
      assert.equal(launch.command, "systemd-run");
      assert.equal(launch.args.filter((argument: string) => argument === "--scope").length, 1);
      assert.ok(launch.args.includes(`--property=AllowedCPUs=${cpus}`));
      assert.ok(launch.args.includes(`--slice=${step.supervisorSlice}`));
      assert.equal(launch.args.includes("systemd-run"), false, "the inner command cannot move itself to another scope");
    } finally { await step.drain(); owner.close(); }
  } finally { hooks.deregister(); }
});
