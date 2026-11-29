import assert from "node:assert/strict";
import { test } from "node:test";
import type { SpawnSyncReturns } from "node:child_process";
import { bindsToProperties, ownUnit, startBoundSlice } from "./bound-slice.ts";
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

test("a slice start the manager never answered is a user-manager fault, asked once; a refusal stays the slice's failure", () => {
  const lost=standIn({status:1,stderr:"Call failed: Connection timed out\n"});
  assert.throws(()=>startBoundSlice(SLICE,OWNER,{},lost.spawn),(error:unknown)=>{
    assert.ok(error instanceof UserBusUnreachableError&&error instanceof HostStateError,String(error));
    assert.equal(error.kind,"user-manager");assert.equal(error.phase,"tooling-setup");
    assert.match(error.message,/StartTransientUnit ssa\(sv\)a\(sa\(sv\)\) nts-tooling-rtest\.slice .*\(1 attempt, not repeatable\): Call failed: Connection timed out/);
    return true;
  });
  assert.deepEqual(lost.calls,[START],"the start of a fixed name is never repeated");
  const refused=standIn({status:1,stderr:`Call failed: Unit ${SLICE} already exists.\n`});
  assert.throws(()=>startBoundSlice(SLICE,OWNER,{},refused.spawn),(error:unknown)=>{
    assert.ok(!(error instanceof HostStateError),String(error));
    assert.equal(String(error),`Error: busctl --user call: Call failed: Unit ${SLICE} already exists. (exit status 1)`);
    return true;
  });
});

test("a start job the manager stops answering keeps its fault's class beside an unanswered cleanup", () => {
  const timedOut={status:1,stderr:`Failed to start ${SLICE}: Connection timed out\n`};
  const stuck=standIn({status:0,stdout:'o "/org/freedesktop/systemd1/job/1"\n'},timedOut,timedOut,timedOut,timedOut);
  assert.throws(()=>startBoundSlice(SLICE,OWNER,{},stuck.spawn),(error:unknown)=>{
    assert.ok(error instanceof UserBusUnreachableError,String(error));assert.equal(error.phase,"tooling-setup");
    assert.match(error.message,/systemctl --user start nts-tooling-rtest\.slice \(2 attempts\).*; cleanup also failed: UserBusUnreachableError: systemd user bus unreachable: systemctl --user stop/);
    return true;
  });
  assert.deepEqual(stuck.calls,[START,`systemctl start ${SLICE}`,`systemctl start ${SLICE}`,`systemctl stop ${SLICE}`,`systemctl stop ${SLICE}`]);
  const answered=standIn({status:0,stdout:'o "/job"\n'},{status:0},{status:0,stdout:`/user.slice/user-1000.slice/user@1000.service/${SLICE}\n`});
  assert.equal(startBoundSlice(SLICE,OWNER,{},answered.spawn),`/user.slice/user-1000.slice/user@1000.service/${SLICE}`);
});
