import {test} from 'node:test';
import assert from 'node:assert/strict';
import type {SpawnSyncReturns} from 'node:child_process';
import {hostFault,startTransientUnit,transientUnit,transientUnitFault,userManager,userManagerAnswers,userManagerFailure,UserBusUnreachableError,UserManagerSignalError,type TransientUnitSpawn,type UserManagerSpawn} from './user-manager.ts';
import {instrumentPolicy} from './step-result.ts';
import {HostStateError} from './host-state.ts';
import {chmodSync,readFileSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {testScratch} from './test-scratch.ts';
import {testEnvironment} from './test-environment.ts';
import {ToolingInstrumentError} from './step-result.ts';
import {spawnTest} from './test-wait.ts';

type Answer={status:number|null;signal?:NodeJS.Signals|null;stdout?:string;stderr?:string;error?:Error};
function scripted(...answers:Answer[]):{spawn:UserManagerSpawn;calls:string[][]}{
  const calls:string[][]=[];
  const spawn:UserManagerSpawn=(command,args)=>{
    calls.push([command,...args]);
    const answer=answers.shift();if(!answer)throw Error('unscripted user-manager call');
    return {pid:1,output:[],stdout:answer.stdout??'',stderr:answer.stderr??'',status:answer.status,signal:answer.signal??null,
      ...(answer.error?{error:answer.error}:{})} as SpawnSyncReturns<string>;
  };
  return {spawn,calls};
}
/** A path expected to answer: a fault it raises is this test's failure, never
 * a host-state hold of its file. */
function answered<T>(call:()=>T):T{
  try{return call();}catch(error){throw new Error(`expected the user manager's answer, got: ${String(error)}`);}
}
const NOT_CONNECTED={status:1,stderr:"Failed to start a.slice: Transport endpoint is not connected\nSee user logs and 'systemctl --user status a.slice' for details.\n"};
const TIMED_OUT={status:1,stderr:'Call failed: Connection timed out\n'};

test('each transport errno, whole-line, is bus evidence; a signal is its own; other answers are neither',()=>{
  for(const text of ['Transport endpoint is not connected','Connection timed out','Connection refused','Connection reset by peer']){
    assert.deepEqual(hostFault({status:1,signal:null,stderr:`Failed to stop a.slice: ${text}\n`}),{bus:`Failed to stop a.slice: ${text}`});
    assert.deepEqual(hostFault({status:1,signal:null,stderr:`Call failed: ${text}\n`}),{bus:`Call failed: ${text}`});
  }
  assert.deepEqual(hostFault({status:null,signal:'SIGKILL',stderr:''}),{signal:'SIGKILL'});
  for(const stderr of ['Failed to connect to bus: No such file or directory','Job for a.slice failed because a timeout was exceeded.',
    'Failed to start a.slice: Unit a.slice has a bad unit file setting.','Call failed: Unit a.slice already exists.','',
    'note: Call failed: Connection timed out','Call failed: Connection timed out (retrying)'])
    assert.equal(hostFault({status:1,signal:null,stderr}),undefined,stderr);
  assert.equal(hostFault({status:0,signal:null,stderr:'Call failed: Connection timed out'}),undefined);
  // Our own spawn timeout is the caller's hang guard, not the host.
  assert.equal(hostFault({status:null,signal:'SIGTERM',stderr:'',error:Object.assign(Error('spawnSync systemctl ETIMEDOUT'),{code:'ETIMEDOUT'})}),undefined);
});

test('unreachable twice is a named host-state error after exactly one retry',()=>{
  const {spawn,calls}=scripted(NOT_CONNECTED,TIMED_OUT);
  assert.throws(()=>userManager('systemctl',['start','a.slice'],{phase:'tooling-setup'},spawn),(error:unknown)=>{
    assert.ok(error instanceof UserBusUnreachableError&&error instanceof HostStateError&&error instanceof ToolingInstrumentError);
    assert.equal(error.kind,'user-manager');assert.equal(error.phase,'tooling-setup');
    assert.deepEqual(instrumentPolicy(error.kind),{verdict:'INSTRUMENT',disposition:'retry'});
    assert.equal(error.message,'systemd user bus unreachable: systemctl --user start a.slice (2 attempts): Failed to start a.slice: Transport endpoint is not connected; then Call failed: Connection timed out');
    const within=error.within('resident cap: a.slice start job not answered');
    assert.ok(within instanceof UserBusUnreachableError);assert.equal(within.cause,error);assert.equal(within.kind,'user-manager');assert.equal(within.phase,'tooling-setup');
    assert.match(within.message,/^resident cap: a\.slice start job not answered: systemd user bus unreachable/);
    return true;
  });
  assert.deepEqual(calls,[['systemctl','--user','start','a.slice'],['systemctl','--user','start','a.slice']]);
});

test('a call ended by a signal names the signal, not the bus',()=>{
  for(const answers of [[{status:null,signal:'SIGKILL'},{status:null,signal:'SIGKILL'}],[TIMED_OUT,{status:null,signal:'SIGKILL'}]] as Answer[][]){
    const {spawn,calls}=scripted(...answers);
    assert.throws(()=>userManager('systemctl',['stop','nts-a.slice'],{phase:'tooling-cleanup'},spawn),(error:unknown)=>{
      assert.ok(error instanceof UserManagerSignalError&&error instanceof HostStateError);
      assert.equal(error.kind,'user-manager');assert.equal(error.phase,'tooling-cleanup');
      assert.match(error.message,/^user manager call ended by signal SIGKILL \(2 attempts\): systemctl --user stop nts-a\.slice; first attempt: /);
      assert.doesNotMatch(error.message,/bus unreachable|undefined/);
      return true;
    });
    assert.equal(calls.length,2);
  }
});

test('a transient fault is answered by its retry, and the answer says so',()=>{
  const {spawn,calls}=scripted(TIMED_OUT,{status:0,stdout:'o "/job"\n'});
  const result=answered(()=>userManager('busctl',['call','x'],{phase:'tooling-setup'},spawn));
  assert.equal(result.status,0);assert.equal(result.retried,true);assert.equal(result.stdout,'o "/job"\n');
  assert.equal(calls.length,2);
});

test('refusals and evidence-free exits return at once, named by status or signal',()=>{
  const refusal=scripted({status:1,stderr:'Job for a.slice failed: invalid unit configuration (job result: dependency).\n'});
  const refused=answered(()=>userManager('systemctl',['start','a.slice'],{phase:'tooling-setup'},refusal.spawn));
  assert.equal(refusal.calls.length,1);assert.equal(refused.retried,false);
  assert.equal(userManagerFailure(refused),'Job for a.slice failed: invalid unit configuration (job result: dependency). (exit status 1)');
  const silent=scripted({status:1});
  const empty=answered(()=>userManager('busctl',['call','x'],{phase:'tooling-setup'},silent.spawn));
  assert.equal(silent.calls.length,1);assert.equal(userManagerFailure(empty),'no stderr (exit status 1)');
  const hung=scripted({status:null,signal:'SIGTERM',error:Object.assign(Error('spawnSync systemctl ETIMEDOUT'),{code:'ETIMEDOUT'})});
  const guard=answered(()=>userManager('systemctl',['stop','nts-a.slice'],{phase:'tooling-cleanup',timeoutMs:5},hung.spawn));
  assert.equal(hung.calls.length,1);assert.equal(userManagerFailure(guard),'no stderr (spawn error: spawnSync systemctl ETIMEDOUT)');
});

test('a call the manager cannot repeat makes one attempt: its transport fault is the error at once, its refusal the caller\'s',()=>{
  const lost=scripted(TIMED_OUT);
  assert.throws(()=>userManager('busctl',['call','StartTransientUnit','a.slice'],{phase:'tooling-setup',once:true},lost.spawn),(error:unknown)=>{
    assert.ok(error instanceof UserBusUnreachableError);assert.equal(error.kind,'user-manager');
    assert.equal(error.message,'systemd user bus unreachable: busctl --user call StartTransientUnit a.slice (1 attempt, not repeatable): Call failed: Connection timed out');
    return true;
  });
  assert.equal(lost.calls.length,1,'never retried');
  const refused=scripted({status:1,stderr:'Call failed: Unit a.slice already exists.\n'});
  const result=answered(()=>userManager('busctl',['call','StartTransientUnit','a.slice'],{phase:'tooling-setup',once:true},refused.spawn));
  assert.equal(result.status,1);assert.equal(refused.calls.length,1);
});

/** A stand-in for systemd-run: its answers in order, its calls recorded. */
function standIn(...answers:Answer[]):{spawn:TransientUnitSpawn;calls:string[][]}{
  const {spawn,calls}=scripted(...answers);
  return {spawn:(command,args)=>spawn(command,args,{encoding:'utf8'}),calls};
}
test('a transient unit whose start the manager never answered is a bus fault; whatever its payload did stays the caller\'s',()=>{
  const refused=standIn({status:1,stderr:'Failed to start transient service unit: Connection timed out\n'});
  assert.throws(()=>transientUnit(['--unit=a','--wait','--pipe','true'],{},refused.spawn),(error:unknown)=>{
    assert.ok(error instanceof UserBusUnreachableError&&error instanceof HostStateError);
    assert.equal(error.kind,'user-manager');assert.equal(error.phase,'tooling-setup');
    assert.match(error.message,/^systemd user bus unreachable: systemd-run --user --unit=a --wait --pipe true: Failed to start transient service unit: Connection timed out \(its unit never started\)$/);
    return true;
  });
  assert.deepEqual(refused.calls,[['systemd-run','--user','--unit=a','--wait','--pipe','true']],'one attempt: the payload may have run');
  const scope=standIn({status:1,stderr:'Failed to start transient scope unit: Transport endpoint is not connected\n'});
  assert.throws(()=>transientUnit(['--scope','true'],{},scope.spawn),UserBusUnreachableError);
  const lost=standIn({status:0,stdout:'payload\n',stderr:'payload said this\nFailed to query unit state: Connection timed out\n'});
  assert.throws(()=>transientUnit(['--wait','--pipe','true'],{},lost.spawn),(error:unknown)=>{
    assert.ok(error instanceof UserBusUnreachableError);assert.equal(error.phase,'tooling-cleanup');
    assert.match(error.message,/its unit's result was never returned/);return true;
  });
  // The payload ran and failed, even printing a manager line of its own first: its result, unchanged.
  for(const answer of [{status:1,stdout:'',stderr:'a recorded case went wrong\n'},
    {status:1,stdout:'case output\n',stderr:'Failed to start transient service unit: Connection timed out\n'},
    {status:1,stderr:'Failed to start transient service unit: Connection timed out\nthe payload went on\n'},
    {status:1,stderr:'Failed to start transient service unit: Unit a.service already exists.\n'},
    {status:0,stdout:'ok\n',stderr:''}] as Answer[]){
    const ran=standIn(answer);
    const result=answered(()=>transientUnit(['true'],{},ran.spawn));
    assert.equal(result.status,answer.status);assert.equal(result.stderr,answer.stderr??'');
  }
  assert.equal(transientUnitFault({status:null,signal:'SIGKILL',stdout:'',stderr:'Failed to start transient service unit: Connection timed out\n'}),undefined,
    'a signal on a scope is its payload\'s');
});

test('an asynchronous transient unit rejects with the bus fault its own output shows; a refusal resolves, and its caller still reads the output',async t=>{
  // A stand-in systemd-run first on PATH, as a timed-out user manager leaves it.
  const bin=testScratch(t,'transient-unit-bus');
  const busFirst=(first:string)=>{const env=testEnvironment();return {...env,PATH:`${first}:${env.PATH}`};};
  writeFileSync(join(bin,'systemd-run'),"#!/bin/sh\necho 'Failed to start transient service unit: Connection timed out' >&2\nexit 1\n");chmodSync(join(bin,'systemd-run'),0o755);
  const lost=startTransientUnit(['--unit=fixture','--wait','--pipe','true'],{env:busFirst(bin)});
  let heard='';lost.child.stderr.on('data',chunk=>{heard+=String(chunk);});
  await assert.rejects(lost.ended,(error:unknown)=>{
    assert.ok(error instanceof UserBusUnreachableError);assert.equal(error.phase,'tooling-setup');
    assert.match(error.message,/systemd-run --user --unit=fixture --wait --pipe true: Failed to start transient service unit: Connection timed out \(its unit never started\)$/);
    return true;
  });
  assert.equal(heard,'Failed to start transient service unit: Connection timed out\n','the caller reads the output the owner judged');
  // The real client refusing an option it does not know: the caller's to judge.
  const refused=startTransientUnit(['--this-option-does-not-exist']);
  let seen='';refused.child.stderr.on('data',chunk=>{seen+=String(chunk);});
  const result=await refused.ended;
  assert.notEqual(result.status,0,'an unknown option is the manager client\'s refusal, not a fault');
  assert.equal(seen,result.stderr,'both the caller and the owner read the whole output');
});

test('a foreground scope relays standard streams and keeps its completion and manager verdict separate', t => {
  const bin = testScratch(t, 'transient-scope-foreground'), calls = join(bin, 'calls');
  writeFileSync(join(bin, 'systemd-run'), `#!/bin/sh
printf '%s\\n' "$2" >> "$TEST_CALLS"
case "$2" in
  missing-bus)
    echo 'Failed to connect to user scope bus via local transport: No such file or directory' >&2
    exit 1 ;;
  attempt-1)
    echo 'Failed to start transient scope unit: Connection timed out' >&2
    exit 1 ;;
  attempt-2)
    read -r line
    printf 'payload: %s\\n' "$line"
    echo 'Failed to query unit state: Connection timed out' >&2
    printf '1\\n' >&3
    exit 1 ;;
esac
exit 2
`, { mode: 0o755 });
  const source = `import { startTransientUnit, TRANSIENT_COMPLETION_FD, UserBusUnreachableError } from ${JSON.stringify(new URL('./user-manager.ts', import.meta.url).href)};
const { child, ended } = startTransientUnit([process.argv[1]], { forwardOutput: true });
let completion = "";
child.stdio[TRANSIENT_COMPLETION_FD].on("data", chunk => { completion += String(chunk); });
try {
  const { status, stderr } = await ended;
  console.log(JSON.stringify({ status, stderr, completion }));
} catch (error) {
  if (!(error instanceof UserBusUnreachableError)) throw error;
  console.log(JSON.stringify({ phase: error.phase, kind: error.kind, completion }));
}`;
  const caller = testEnvironment();
  const run = (mode: string) => {
    const result = spawnTest(process.execPath, ['--input-type=module', '-e', source, mode], {
      env: { ...caller, PATH: `${bin}:${caller.PATH}`, TEST_CALLS: calls },
      input: 'caller input\n', encoding: 'utf8',
    });
    assert.equal(result.status, 0, result.stderr);
    const lines = result.stdout.trimEnd().split('\n');
    return { stdout: lines.slice(0, -1), verdict: JSON.parse(lines.at(-1)!), stderr: result.stderr };
  };
  const missing = run('missing-bus');
  assert.match(missing.stderr, /Failed to connect to user scope bus.*No such file or directory/);
  assert.deepEqual(missing.verdict, { status: 1, stderr: missing.stderr, completion: '' });
  const first = run('attempt-1');
  assert.match(first.stderr, /Failed to start transient scope unit: Connection timed out/);
  assert.deepEqual(first.verdict, { phase: 'tooling-setup', kind: 'user-manager', completion: '' });
  const second = run('attempt-2');
  assert.deepEqual(second.stdout, ['payload: caller input']);
  assert.equal(second.stderr, 'Failed to query unit state: Connection timed out\n');
  assert.deepEqual(second.verdict, { status: 1, stderr: second.stderr, completion: '1\n' });
  assert.equal(readFileSync(calls, 'utf8'), 'missing-bus\nattempt-1\nattempt-2\n', 'each requested attempt launches once');
});

test('the liveness wait returns when the manager answers, and past its bound is a named fault, never a pass',async()=>{
  let time=0,asked=0;
  const answers=[false,false,true];
  await userManagerAnswers({boundMs:60_000,intervalMs:1,now:()=>time,probe:async()=>{asked++;time+=10_000;return {answered:answers.shift()!,evidence:'Call failed: Connection timed out'};}});
  assert.equal(asked,3);
  time=0;asked=0;
  await assert.rejects(userManagerAnswers({boundMs:30_000,intervalMs:1,now:()=>time,probe:async()=>{asked++;time+=10_000;return {answered:false,evidence:'Failed to connect to bus: Connection timed out'};}}),(error:unknown)=>{
    assert.ok(error instanceof UserBusUnreachableError);assert.equal(error.kind,'user-manager');
    assert.match(error.message,/^systemd user manager did not answer a liveness call within 30 s \(3 calls\): Failed to connect to bus: Connection timed out$/);
    return true;
  });
  assert.equal(asked,3);
});
