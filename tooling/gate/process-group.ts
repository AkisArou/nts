// The one owner of signals sent to another process. Only a directly spawned
// detached child grants a process-group signal owner, and only a scope the
// caller started grants a member signal owner. Every send first refuses PID 1
// and below, the caller's parent and the systemd user manager, by name: an
// orphan's parent is the user manager, so a parent is never a target (#1288).
// The source audit (command-signals.ts) rejects any other signal site.
import type {ChildProcess} from 'node:child_process';
import {readFileSync,readdirSync} from 'node:fs';
import {setTimeout as pause} from 'node:timers/promises';
import {liveProcessStat,readProcessStat,readProcessStats,type StatReader} from '../differential/process-stat/main.ts';
import {userManagerPids} from './host-observations.ts';

/** What a target is refused against: the caller's parent, read when it signals,
 * and the user manager's PIDs, from the caller's own cgroup's manager. */
export type SignalTargetObservations={parent:()=>number;manager:()=>{scope:string;pids:readonly number[]}};
const liveSignalTargets:SignalTargetObservations={parent:()=>process.ppid,manager:userManagerPids};

/** Refuses, by name, every target no owned signal may reach. A manager that
 * cannot be established refuses every target: the check fails closed. */
export function assertSignalTarget(target:number,observations:SignalTargetObservations=liveSignalTargets):void{
  if(!Number.isSafeInteger(target)||target<=1)throw Error(`refusing to signal PID ${target}: PID 1 and below are never a signal target`);
  if(target===observations.parent())throw Error(`refusing to signal PID ${target}: it is this process's parent, which becomes the user manager when the parent exits`);
  let manager:{scope:string;pids:readonly number[]};
  try{manager=observations.manager();}
  catch(error){throw Error(`refusing to signal PID ${target}: cannot establish the user manager's PID: ${String(error)}`,{cause:error});}
  if(!manager.pids.length)throw Error(`refusing to signal PID ${target}: cannot establish the user manager's PID: ${manager.scope} names no process`);
  if(manager.pids.includes(target))throw Error(`refusing to signal PID ${target}: it is the systemd user manager (${manager.scope})`);
}

export type ProcessGroupIdentity={group:number;session:number;started:number;live?:boolean};
/** A persisted observation grants no signal authority. */
export type ProcessGroupBirth={version:1;pid:number;started:number;boot:string};
const bootIdentity=()=>readFileSync('/proc/sys/kernel/random/boot_id','utf8').trim();
const identityAt=(pid:number):ProcessGroupIdentity|undefined=>readProcessStat(pid);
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
    throw Error('refusing to stop a changed command group');
}

/** Capture synchronously, before the parent can reap a fast child. Linux keeps
 * a PGID reserved while any group member lives, so an exited leader does not
 * revoke this group's signal authority. An observed new leader must still
 * match the captured birth identity. This is active-process's shared fence.
 * Each signal first passes assertSignalTarget, which fails closed: on a host
 * where the user manager cannot be established (no unified cgroup, no
 * user@<uid>.service for this uid, an unreadable or empty init.scope), every
 * signal is refused by name rather than sent unchecked. */
export function ownedProcessGroup(child:ChildProcess,targets:SignalTargetObservations=liveSignalTargets){
  const pid=child.pid;
  if(pid===undefined)return;
  if(!Number.isSafeInteger(pid)||pid<=1)throw Error('spawned command has no owned process group');
  let birth:ProcessGroupIdentity,observation:ProcessGroupBirth;
  try{
    const observed=identityAt(pid);
    if(!observed||observed.group!==pid||observed.session!==pid)throw Error('spawned command has no owned process group');
    birth=observed;
    observation=Object.freeze({version:1,pid,started:birth.started,boot:bootIdentity()});
  }catch(error){
    // Ownership acquisition failed. Kill only the child handle we just
    // spawned; there is no authority to signal a negative group here.
    try{child.kill('SIGKILL');}
    catch(cleanup){throw new AggregateError([error,cleanup],'process-group acquisition and spawned-child cleanup failed');}
    throw error;
  }
  return {pid,started:birth.started,observation,assertEmpty():void{assertObservedGroupEmpty(observation);},signal(signal:NodeJS.Signals):void{
    assertProcessGroupIdentity(pid,birth,identityAt(pid));
    assertSignalTarget(pid,targets);
    try{process.kill(-pid,signal);}
    catch(error){if((error as NodeJS.ErrnoException).code!=='ESRCH')throw error;}
  }};
}

const unifiedCgroup=(pid:number):string|undefined=>/^0::(\/.*)$/m.exec(readFileSync(`/proc/${pid}/cgroup`,'utf8'))?.[1];

/** A member of a scope or service the caller started itself (a launched
 * browser's renderer). Membership and birth are captured now and checked
 * again before the signal, so a reused PID or a departed member refuses. */
export function ownedScopeMember(scope:string,pid:number,targets:SignalTargetObservations=liveSignalTargets){
  if(!scope.startsWith('/')||scope.split('/').includes('..')||!/\/[^/]+\.(?:scope|service)$/.test(scope)||/\/(?:init\.scope|user@\d+\.service)$/.test(scope))
    throw Error(`refusing a signal owner for ${JSON.stringify(scope)}: not a started scope or service`);
  assertSignalTarget(pid,targets);
  const birth=identityAt(pid);
  if(!birth||unifiedCgroup(pid)!==scope)throw Error(`refusing a signal owner for PID ${pid}: not a live member of ${scope}`);
  return {pid,started:birth.started,signal(signal:NodeJS.Signals):void{
    const current=identityAt(pid);
    if(!current||current.started!==birth.started||unifiedCgroup(pid)!==scope)throw Error(`refusing to signal PID ${pid}: it is no longer the member of ${scope} it was`);
    assertSignalTarget(pid,targets);
    process.kill(pid,signal);
  }};
}
