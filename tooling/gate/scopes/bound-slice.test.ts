import assert from "node:assert/strict";
import { test } from "node:test";
import type { SpawnSyncReturns } from "node:child_process";
import { bindsToProperties, ownUnit, placementRefusal, startBoundSlice, type SliceHold } from "./bound-slice.ts";
import { HostStateError } from "../host-state.ts";
import { UserBusUnreachableError, type UserManagerSpawn } from "../user-manager.ts";

test("ownUnit is the scope or service below the user manager, and nothing else", () => {
  const user = "/user.slice/user-1000.slice/user@1000.service";
  assert.equal(ownUnit(`0::${user}/tmux-spawn-abc.scope`), "tmux-spawn-abc.scope");
  assert.equal(ownUnit(`0::${user}/nts-tooling-x.slice/run-step.scope`), "run-step.scope");
  assert.equal(ownUnit(`0::${user}/nts-full-check.service`), "nts-full-check.service");
  // In a slice, not a unit of its own: nothing to bind to.
  assert.equal(ownUnit(`0::${user}/nts.slice/nts-tooling.slice`), undefined);
  // The user manager's own scope names the manager, not a unit under it.
  assert.equal(ownUnit(`0::${user}`), undefined);
  // Outside a user manager's subtree (a system service, a bare cgroup).
  assert.equal(ownUnit("0::/system.slice/cron.service"), undefined);
  assert.equal(ownUnit("0::/"), undefined);
});

test("bindsToProperties binds and orders the stop, or is empty unbound", () => {
  assert.deepEqual(bindsToProperties("run-step.scope"),
    ["BindsTo", "as", "1", "run-step.scope", "After", "as", "1", "run-step.scope"]);
  assert.deepEqual(bindsToProperties(undefined), []);
});

/** A stand-in user manager: each call answered in order, every call recorded. */
function standIn(...answers:{status:number|null;stdout?:string;stderr?:string;signal?:NodeJS.Signals}[]):{spawn:UserManagerSpawn;calls:string[]}{
  const calls:string[]=[];
  const spawn:UserManagerSpawn=(command,args)=>{
    calls.push([command,...args.filter(arg=>arg!=='--user').slice(0,args[1]==='call'?5:2)].join(' '));
    const answer=answers.shift();if(!answer)throw Error('unscripted user-manager call: '+[command,...args].join(' '));
    return {pid:1,output:[],stdout:answer.stdout??'',stderr:answer.stderr??'',status:answer.status,signal:answer.signal??null} as SpawnSyncReturns<string>;
  };
  return {spawn,calls};
}
const SLICE='nts-tooling-rtest.slice',OWNER='run-step.scope';
const START='busctl call org.freedesktop.systemd1 /org/freedesktop/systemd1 org.freedesktop.systemd1.Manager StartTransientUnit';
// The slice's parent, held by an owner (a BindsTo), as the placement rule asks.
const PARENT='nts-tooling.slice',SHOW=`systemctl show ${PARENT}`;
const held=(invocation='aa')=>({status:0,stdout:`LoadState=loaded\nActiveState=active\nBindsTo=${OWNER}\nInvocationID=${invocation}\n`});

test("a slice start the manager never answered is a user-manager fault, asked once; a refusal stays the slice's failure", () => {
  const lost=standIn(held(),{status:1,stderr:"Call failed: Connection timed out\n"});
  assert.throws(()=>startBoundSlice(SLICE,OWNER,{},lost.spawn),(error:unknown)=>{
    assert.ok(error instanceof UserBusUnreachableError&&error instanceof HostStateError,String(error));
    assert.equal(error.kind,"user-manager");assert.equal(error.phase,"tooling-setup");
    assert.match(error.message,/StartTransientUnit ssa\(sv\)a\(sa\(sv\)\) nts-tooling-rtest\.slice .*\(1 attempt, not repeatable\): Call failed: Connection timed out/);
    return true;
  });
  assert.deepEqual(lost.calls,[SHOW,START],"the start of a fixed name is never repeated");
  const refused=standIn(held(),{status:1,stderr:`Call failed: Unit ${SLICE} already exists.\n`});
  assert.throws(()=>startBoundSlice(SLICE,OWNER,{},refused.spawn),(error:unknown)=>{
    assert.ok(!(error instanceof HostStateError),String(error));
    assert.equal(String(error),`Error: busctl --user call: Call failed: Unit ${SLICE} already exists. (exit status 1)`);
    return true;
  });
});

test("a start job the manager stops answering keeps its fault's class beside an unanswered cleanup", () => {
  const timedOut={status:1,stderr:`Failed to start ${SLICE}: Connection timed out\n`};
  const stuck=standIn(held(),{status:0,stdout:'o "/org/freedesktop/systemd1/job/1"\n'},timedOut,timedOut,timedOut,timedOut);
  assert.throws(()=>startBoundSlice(SLICE,OWNER,{},stuck.spawn),(error:unknown)=>{
    assert.ok(error instanceof UserBusUnreachableError,String(error));assert.equal(error.phase,"tooling-setup");
    assert.match(error.message,/systemctl --user start nts-tooling-rtest\.slice \(2 attempts\).*; cleanup also failed: UserBusUnreachableError: systemd user bus unreachable: systemctl --user stop/);
    return true;
  });
  assert.deepEqual(stuck.calls,[SHOW,START,`systemctl start ${SLICE}`,`systemctl start ${SLICE}`,`systemctl stop ${SLICE}`,`systemctl stop ${SLICE}`]);
  const answered=standIn(held(),{status:0,stdout:'o "/job"\n'},{status:0},{status:0,stdout:`/user.slice/user-1000.slice/user@1000.service/${SLICE}\n`},held());
  assert.equal(startBoundSlice(SLICE,OWNER,{},answered.spawn),`/user.slice/user-1000.slice/user@1000.service/${SLICE}`);
});

test("a placement is refused unless its parent lasts or an owner holds it: running alone is not held", () => {
  const holds=(map:Record<string,SliceHold>)=>(slice:string)=>map[slice];
  const live={active:true,bound:true,invocation:'aa'},unbound={active:true,bound:false,invocation:'bb'};
  // The counterexample: an active, empty parent bound to nothing is a leftover, not an owner.
  assert.match(placementRefusal('nts-ragentjob-r00000001-t00000002.slice','start',holds({'nts-ragentjob-r00000001.slice':unbound}))!,
    /parent nts-ragentjob-r00000001\.slice is active but bound to no owner; .*#1369/);
  assert.match(placementRefusal('nts-ragentjob-r00000001-t00000002.slice','start',holds({}))!,/is not loaded/);
  assert.equal(placementRefusal('nts-ragentjob-r00000001-t00000002.slice','start',holds({'nts-ragentjob-r00000001.slice':live})),undefined);
  assert.equal(placementRefusal('nts-ragentjob-r00000001.slice','start',()=>{throw Error('a rank slice lasts; nothing is asked');}),undefined);
  assert.equal(placementRefusal('nts-r00000001.slice','start',()=>{throw Error('nts.slice lasts');}),undefined);
  // A unit joins a held slice, or an implicit leaf that stops with its held parent; never an implicit leaf in a rank slice.
  assert.equal(placementRefusal('nts-ragentjob-r00000001.slice','join',holds({'nts-ragentjob-r00000001.slice':live})),undefined);
  assert.match(placementRefusal('nts-ragentjob-r00000001.slice','join',holds({}))!,/created implicitly in nts-ragentjob\.slice/);
  assert.equal(placementRefusal('nts-ragentjob-r00000001-t00000002.slice','join',holds({'nts-ragentjob-r00000001.slice':live})),undefined);
  assert.equal(placementRefusal('nts-ragentjob.slice','join',()=>undefined),undefined);
  assert.equal(placementRefusal('ntsfixturecpu0123.slice','join',()=>undefined),undefined);
});

test("a slice whose parent no owner holds is refused before anything starts", () => {
  const leftover=standIn({status:0,stdout:'LoadState=loaded\nActiveState=active\nBindsTo=\nInvocationID=aa\n'});
  assert.throws(()=>startBoundSlice(SLICE,OWNER,{},leftover.spawn),/nts-tooling\.slice is active but bound to no owner/);
  assert.deepEqual(leftover.calls,[SHOW],"nothing was started");
});

test("a parent that stopped while the slice started, and came back implicitly, is stopped with it", () => {
  const group={status:0,stdout:`/user.slice/user-1000.slice/user@1000.service/${SLICE}\n`};
  const raced=standIn(held('aa'),{status:0,stdout:'o "/job"\n'},{status:0},group,
    {status:0,stdout:'LoadState=loaded\nActiveState=active\nBindsTo=\nInvocationID=bb\n'},{status:0},{status:0});
  assert.throws(()=>startBoundSlice(SLICE,OWNER,{},raced.spawn),/its parent nts-tooling\.slice stopped while it started/);
  assert.deepEqual(raced.calls,[SHOW,START,`systemctl start ${SLICE}`,`systemctl show ${SLICE}`,SHOW,`systemctl stop ${PARENT}`,`systemctl stop ${SLICE}`]);
});
