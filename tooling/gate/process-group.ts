// The one owner of signals sent to another process. Only a directly spawned
// detached child grants a process-group signal owner, and only a scope the
// caller started grants a member signal owner. Every send first refuses PID 1
// and below, the caller's parent and the systemd user manager, by name: an
// orphan's parent is the user manager, so a parent is never a target (#1288).
// The source audit (command-signals.ts) rejects any other signal site.
import type {ChildProcess} from 'node:child_process';
import {readFileSync,readdirSync} from 'node:fs';
import {setTimeout as pause} from 'node:timers/promises';
import {liveProcessStat,processEntryGone,readProcessStat,readProcessStats,type ProcessStat,type StatReader} from '../differential/process-stat/main.ts';
import {userManagerPids} from './host-observations.ts';

type ManagerScope={scope:string;pids:readonly number[]};
const managerInitScope=/\/user@\d+\.service\/init\.scope(?:\/|$)/;
const unifiedCgroup=(pid:number):string|undefined=>/^0::(\/.*)$/m.exec(readFileSync(`/proc/${pid}/cgroup`,'utf8'))?.[1];

/** Read the scope once per decision. Keep its membership even if a member
 * moves before the target's own process records are read. */
export type SignalTargetObservations=Readonly<{
  parent:()=>number;manager:()=>ManagerScope;stat:StatReader;cgroup:(pid:number)=>string|undefined;
}>;
export const liveSignalTargets:SignalTargetObservations=Object.freeze({
  parent:()=>process.ppid,manager:userManagerPids,stat:liveProcessStat,cgroup:unifiedCgroup,
});

function assertSignalExclusions(target:number,observations:SignalTargetObservations):ManagerScope{
  if(!Number.isSafeInteger(target)||target<=1)throw Error(`refusing to signal PID ${target}: PID 1 and below are never a signal target`);
  if(target===observations.parent())throw Error(`refusing to signal PID ${target}: it is this process's parent, which becomes the user manager when the parent exits`);
  let manager:ManagerScope;
  try{manager=observations.manager();}
  catch(error){throw Error(`refusing to signal PID ${target}: cannot establish the user manager's PID: ${String(error)}`,{cause:error});}
  if(!manager.pids.length)throw Error(`refusing to signal PID ${target}: cannot establish the user manager's PID: ${manager.scope} names no process`);
  if(manager.pids.includes(target))throw managerRefusal(target,manager.scope);
  return manager;
}

const managerRefusal=(pid:number,scope:string)=>Error(`refusing to signal PID ${pid}: it is the systemd user manager (${scope})`);

function signalStat(pid:number,stat:StatReader):ProcessStat|undefined{
  try{return readProcessStat(pid,stat);}
  catch(error){throw Error(`refusing to signal PID ${pid}: cannot read its process stat: ${String(error)}`,{cause:error});}
}

function assertSignalBirth(pid:number,current:ProcessStat|undefined,started?:number):asserts current is ProcessStat{
  if(!current?.live)throw Error(`refusing to signal PID ${pid}: the process is no longer live`);
  if(started!==undefined&&current.started!==started)
    throw Error(`refusing to signal PID ${pid}: its start time changed from ${started} to ${current.started}`);
}

function signalCgroup(pid:number,observe:SignalTargetObservations['cgroup']):string|undefined{
  let scope:string|undefined;
  try{scope=observe(pid);}
  catch(error){
    if(processEntryGone(error))return;
    throw Error(`refusing to signal PID ${pid}: cannot read its cgroup: ${String(error)}`,{cause:error});
  }
  if(scope===undefined)throw Error(`refusing to signal PID ${pid}: its cgroup has no unified hierarchy`);
  return scope;
}

function assertOutsideManagerScope(pid:number,scope:string,manager:ManagerScope):void{
  if(scope===manager.scope||scope.startsWith(manager.scope+'/')||managerInitScope.test(scope))throw managerRefusal(pid,scope);
}

/** A positive PID needs a live birth on both sides of its cgroup read.
 * The target's own cgroup independently rules out the manager's init.scope. */
export function assertSignalTarget(pid:number,observations:SignalTargetObservations=liveSignalTargets,started?:number){
  const manager=assertSignalExclusions(pid,observations);
  const birth=signalStat(pid,observations.stat);
  assertSignalBirth(pid,birth,started);
  const scope=signalCgroup(pid,observations.cgroup);
  if(scope===undefined)throw Error(`refusing to signal PID ${pid}: its cgroup entry disappeared`);
  const current=signalStat(pid,observations.stat);
  assertSignalBirth(pid,current,birth.started);
  assertOutsideManagerScope(pid,scope,manager);
  return {stat:current,scope};
}

export type ProcessGroupIdentity={group:number;session:number;started:number;live?:boolean};
/** A persisted observation grants no signal authority. */
export type ProcessGroupBirth={version:1;pid:number;started:number;boot:string};
const bootIdentity=()=>readFileSync('/proc/sys/kernel/random/boot_id','utf8').trim();
export type ProcessGroupObservations={boot:()=>string;pids:()=>Iterable<number>;stat:StatReader};
const liveGroupObservations:ProcessGroupObservations={boot:bootIdentity,pids:()=>readdirSync('/proc').filter(name=>/^\d+$/.test(name)).map(Number),stat:liveProcessStat};

/** Read-only recovery. On this boot, empty means no live member with both
 * the recorded PGID and session and a start at/after the captured birth.
 * A different boot proves every process from the recorded boot is gone.
 * This never reconstructs a signaller from disk or from the process scan. */
export function assertObservedGroupEmpty(value:unknown,observations:ProcessGroupObservations=liveGroupObservations):void{
  const member=observedGroupMember(value,observations);
  if(member!==undefined)throw Error(`owned command group ${(value as ProcessGroupBirth).pid} has not drained: live member ${member}`);
}

function observedGroupMember(value:unknown,observations:ProcessGroupObservations):number|undefined{
  const birth=value as ProcessGroupBirth;
  if(!birth||typeof birth!=='object'||Array.isArray(birth)||Object.keys(birth).sort().join(',')!=='boot,pid,started,version'
    ||birth.version!==1||!Number.isSafeInteger(birth.pid)||birth.pid<=1||!Number.isSafeInteger(birth.started)||birth.started<=0
    ||typeof birth.boot!=='string'||!/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/.test(birth.boot))throw Error('invalid persisted command group birth');
  if(birth.boot!==observations.boot())return undefined;
  for(const [name,process] of readProcessStats(observations.pids(),observations.stat)){
    if(process.live&&process.group===birth.pid&&process.session===birth.pid&&process.started>=birth.started)
      return name;
  }
  return undefined;
}

/** Join the group after its owner has stopped it and reaped its leader. */
export async function waitForObservedGroupEmpty(birth:ProcessGroupBirth):Promise<void>{
  while(observedGroupMember(birth,liveGroupObservations)!==undefined)await pause(100);
}

export function assertProcessGroupIdentity(pid:number,birth:ProcessGroupIdentity,current:ProcessGroupIdentity|undefined):void{
  if(current&&(current.started!==birth.started||current.group!==pid||current.session!==pid))
    throw Error(`refusing to stop a changed command group (PID ${pid})`);
}

/** Capture synchronously, before the parent can reap a fast child. Linux keeps
 * a PGID reserved while any group member lives, so an exited leader does not
 * revoke this group's signal authority. An observed new leader must still
 * match the captured birth identity. This is active-process's shared fence.
 * Each signal first checks signal exclusions, which fail closed: on a host
 * where the user manager cannot be established (no unified cgroup, no
 * user@<uid>.service for this uid, an unreadable or empty init.scope), every
 * signal is refused by name rather than sent unchecked. */
export function ownedProcessGroup(child:ChildProcess,targets:SignalTargetObservations=liveSignalTargets){
  const pid=child.pid;
  if(pid===undefined)return;
  if(!Number.isSafeInteger(pid)||pid<=1)throw Error('spawned command has no owned process group');
  let birth:ProcessStat|undefined,observation:ProcessGroupBirth;
  try{
    birth=signalStat(pid,liveProcessStat);
    if(!birth||birth.group!==pid||birth.session!==pid)throw Error('spawned command has no owned process group');
    observation=Object.freeze({version:1,pid,started:birth.started,boot:bootIdentity()});
  }catch(error){
    // A captured birth can still authorize cleanup of the spawned child.
    // Group ownership was not established.
    if(!birth)throw error;
    try{assertSignalTarget(pid,targets,birth.started);child.kill('SIGKILL');}
    catch(cleanup){throw new AggregateError([error,cleanup],'process-group acquisition and spawned-child cleanup failed');}
    throw error;
  }
  const identity=birth;
  return {pid,started:identity.started,observation,assertEmpty():void{assertObservedGroupEmpty(observation);},signal(signal:NodeJS.Signals):boolean{
    const manager=assertSignalExclusions(pid,targets);
    let leader=signalStat(pid,targets.stat);
    assertProcessGroupIdentity(pid,identity,leader);
    if(leader?.live){
      const scope=signalCgroup(pid,targets.cgroup);
      leader=signalStat(pid,targets.stat);
      assertProcessGroupIdentity(pid,identity,leader);
      if(scope!==undefined)assertOutsideManagerScope(pid,scope,manager);
      else if(leader?.live)throw Error(`refusing to signal PID ${pid}: its cgroup entry disappeared while the leader is live`);
    }
    // The kernel retains the PGID while any member survives, even if a
    // member exits and a successor takes its place during a /proc scan.
    // A successful send can reach only leftovers or a zombie. The return
    // value records a live leader at the final fence and a successful send.
    // Linux wait status and procfs record the fatal signal without its sender.
    // If the leader self-SIGKILLs between the final stat read and kill(), the
    // syscall can succeed on its zombie and the waited SIGKILL is identical.
    // The Rust supervisor uses the same evidence and has the same limit.
    try{process.kill(-pid,signal);return leader?.live===true;}
    catch(error){if((error as NodeJS.ErrnoException).code!=='ESRCH')throw error;return false;}
  }};
}

/** A member of a scope or service the caller started itself (a launched
 * browser's renderer). Membership and birth are captured now and checked
 * again before the signal, so a reused PID or a departed member refuses. */
export function ownedScopeMember(scope:string,pid:number,targets:SignalTargetObservations=liveSignalTargets){
  if(!scope.startsWith('/')||scope.split('/').includes('..')||!/\/[^/]+\.(?:scope|service)$/.test(scope)||/\/(?:init\.scope|user@\d+\.service)$/.test(scope))
    throw Error(`refusing a signal owner for ${JSON.stringify(scope)}: not a started scope or service`);
  const birth=assertSignalTarget(pid,targets);
  if(birth.scope!==scope)throw Error(`refusing a signal owner for PID ${pid}: not a live member of ${scope}`);
  return {pid,started:birth.stat.started,signal(signal:NodeJS.Signals):void{
    const current=assertSignalTarget(pid,targets,birth.stat.started);
    if(current.scope!==scope)throw Error(`refusing to signal PID ${pid}: it is no longer the member of ${scope} it was`);
    process.kill(pid,signal);
  }};
}
