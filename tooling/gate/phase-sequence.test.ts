// The phase sequence's stop: nothing starts after it, the signal received is
// the signal passed on, only to the owned group, a stop during spawn still
// reaches the child, and escalation is armed only while a stopped phase runs.
//
//   node --test tooling/gate/phase-sequence.test.ts
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {spawn,type ChildProcess} from 'node:child_process';
import {once} from 'node:events';
import {existsSync,readFileSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {PhaseSequence,type PhaseEffects} from './phase-sequence.ts';
import {ownedProcessGroup} from './process-group.ts';
import type {CommandCloser} from '../differential/command-entry/main.ts';
import {testScratch} from './test-scratch.ts';
import {testEnvironment} from './test-environment.ts';
import {waitFor} from './test-wait.ts';

const helper=new URL('../differential/command-entry/main.ts',import.meta.url).href;
const phases=new URL('./phase-sequence.ts',import.meta.url).href;

/** A sequence whose closer the test holds, and whose escalation timers it counts. */
function sequence(effects:Partial<PhaseEffects>={}){
  const held:{closer?:CommandCloser}={},timers={armed:0,fired:0};
  const own=new PhaseSequence('test',{register:(_name,closer)=>{held.closer=closer;return()=>{held.closer=undefined;};},
    arm:(callback,milliseconds)=>{
      timers.armed++;let live=true;
      const timer=setTimeout(()=>{live=false;timers.armed--;timers.fired++;callback();},milliseconds);
      return()=>{if(live){live=false;timers.armed--;clearTimeout(timer);}};
    },...effects});
  return {own,held,timers};
}
/** A node child that says it is ready, then does what `body` says on
 * SIGTERM/SIGINT/SIGHUP; a message port keeps it alive until then. */
const child=(ready:string,body:string):[string,string[]]=>[process.execPath,['-e',`const fs=require('node:fs');${body};new (require('node:worker_threads').MessageChannel)().port1.on('message',()=>{});fs.writeFileSync(${JSON.stringify(ready)},String(process.pid));`]];

test('a stop starts nothing after it, and a run asked for after it says so without spawning',async()=>{
  let spawned=0;
  const {own,held}=sequence({spawn:(command,args,options)=>{spawned++;return spawn(command,args,options);}});
  held.closer!.cancel!({kind:'signal',signal:'SIGTERM'});
  assert.equal(own.stopped,'SIGTERM');assert.equal(own.signal.aborted,true);
  const result=await own.run('true',[],{env:testEnvironment()});
  assert.deepEqual([result.started,result.stopped,result.status,spawned],[false,'SIGTERM',null,0]);
  own.end();assert.equal(held.closer,undefined);
});

test('a stop that arrives while the phase is being spawned still reaches the child',async()=>{
  let own!:PhaseSequence;
  ({own}=sequence({spawn:(command,args,options)=>{
    const started=spawn(command,args,options);
    // The window between spawn and taking the group.
    own.stop({kind:'signal',signal:'SIGINT'});
    return started;
  }}));
  // Blocked until a signal ends it: SIGINT's default action.
  const result=await own.run('tail',['-f','/dev/null'],{env:testEnvironment()});
  assert.deepEqual([result.started,result.signal,result.stopped],[true,'SIGINT','SIGINT']);
});

for(const signal of ['SIGTERM','SIGINT','SIGHUP'] as const)test(`a ${signal} reaches only the owned group, as ${signal}, and the close waits for its drain`,async t=>{
  const root=testScratch(t,'phase-signal'),ready=join(root,'ready'),seen=join(root,'seen'),bystander=join(root,'bystander');
  // Not the sequence's: a process of the test's own, in a group of its own.
  const outside=spawn(...child(bystander,`for(const s of ['SIGTERM','SIGINT','SIGHUP'])process.on(s,()=>{fs.writeFileSync(${JSON.stringify(bystander+'.signalled')},s);process.exit(0);})`),{detached:true,stdio:'ignore',env:testEnvironment()});
  const outsideClosed=once(outside,'close');
  t.after(async()=>{if(outside.exitCode===null&&outside.signalCode===null){outside.kill('SIGKILL');await outsideClosed;}});
  const {own,held,timers}=sequence();
  const [command,args]=child(ready,`process.on(${JSON.stringify(signal)},()=>{fs.writeFileSync(${JSON.stringify(seen)},${JSON.stringify(signal)});process.exit(0);})`);
  const result=own.run(command,args,{env:testEnvironment()});
  await waitFor('the phase and the bystander to start',()=>existsSync(ready)&&existsSync(bystander));
  held.closer!.cancel!({kind:'signal',signal});
  await held.closer!.close({reason:{kind:'signal',signal},code:0,failures:[]});
  assert.equal(readFileSync(seen,'utf8'),signal,'the drain waited for the phase, which got the same signal');
  const ended=await result;
  assert.deepEqual([ended.status,ended.stopped,ended.error],[0,signal,undefined]);
  assert.equal(existsSync(bystander+'.signalled'),false,'a group the sequence does not own is not signalled');
  assert.deepEqual([timers.armed,timers.fired],[0,0],'escalation is cleared by the close');
});

test('a phase that drains within the grace gets no SIGKILL, and nothing stays armed after its close',async t=>{
  const root=testScratch(t,'phase-drain'),ready=join(root,'ready');
  const {own,held,timers}=sequence({graceMs:5000});
  const [command,args]=child(ready,`process.on('SIGTERM',()=>setTimeout(()=>process.exit(7),1000))`);
  const result=own.run(command,args,{env:testEnvironment()});
  await waitFor('the phase to start',()=>existsSync(ready));
  held.closer!.cancel!({kind:'signal',signal:'SIGTERM'});
  assert.equal(timers.armed,1,'the stop arms one escalation');
  const ended=await result;
  assert.deepEqual([ended.status,ended.signal],[7,null],'it drained by itself');
  assert.deepEqual([timers.armed,timers.fired],[0,0]);
});

test('a stopped phase whose leader ends first keeps its grace: the close waits for the members still draining',async t=>{
  const root=testScratch(t,'phase-members'),ready=join(root,'ready'),drained=join(root,'drained');
  const {own,held,timers}=sequence({graceMs:5000});
  const [node,args]=child(ready,`process.on('SIGTERM',()=>setTimeout(()=>{fs.writeFileSync(${JSON.stringify(drained)},'drained');process.exit(0);},1000))`);
  // The shell leader dies by the SIGTERM at once; its member, in the same group, drains for a second.
  const result=own.run('sh',['-c','"$@" & wait','leader',node,...args],{env:testEnvironment()});
  await waitFor('the member to start',()=>existsSync(ready));
  held.closer!.cancel!({kind:'signal',signal:'SIGTERM'});
  const ended=await result;
  assert.equal(ended.signal,'SIGTERM','the leader ended by the stop');
  assert.equal(existsSync(drained),true,'the phase ended only once its member had drained');
  assert.equal(ended.error,undefined);
  assert.deepEqual([timers.armed,timers.fired],[0,0],'and was never killed');
});

test('a cancelled phase alone gets SIGTERM; the sequence and its other phases keep running',async t=>{
  const root=testScratch(t,'phase-cancel'),ready=join(root,'ready'),other=join(root,'other'),seen=join(root,'seen');
  const {own,held,timers}=sequence({graceMs:5000});
  const cancel=new AbortController();
  const [command,args]=child(ready,`process.on('SIGTERM',()=>{fs.writeFileSync(${JSON.stringify(seen)},'SIGTERM');process.exit(0);})`);
  const cancelled=own.run(command,args,{env:testEnvironment(),cancel:cancel.signal});
  const [otherCommand,otherArgs]=child(other,`process.on('SIGTERM',()=>process.exit(0))`);
  const kept=own.run(otherCommand,otherArgs,{env:testEnvironment()});
  await waitFor('both phases to start',()=>existsSync(ready)&&existsSync(other));
  cancel.abort();
  const ended=await cancelled;
  assert.deepEqual([readFileSync(seen,'utf8'),ended.status,ended.stopped],['SIGTERM',0,undefined],'the cancel is the phase\'s own, not a stop');
  assert.equal(own.stopped,undefined,'the sequence was not stopped');
  assert.ok(process.kill(Number(readFileSync(other,'utf8')),0),'the other phase still runs');
  held.closer!.cancel!({kind:'signal',signal:'SIGTERM'});
  assert.equal((await kept).stopped,'SIGTERM');
  assert.deepEqual([timers.armed,timers.fired],[0,0]);
  const late=await own.run('true',[],{env:testEnvironment(),cancel:AbortSignal.abort()});
  assert.equal(late.started,false,'after the stop nothing starts, cancelled or not');
});

test('a phase that outlives the grace is killed, and only its own group',async t=>{
  const root=testScratch(t,'phase-escalate'),ready=join(root,'ready');
  const groups:ReturnType<typeof ownedProcessGroup>[]=[];
  const {own,held,timers}=sequence({graceMs:300,group:(spawned:ChildProcess)=>{const group=ownedProcessGroup(spawned);groups.push(group);return group;}});
  const [command,args]=child(ready,`process.on('SIGTERM',()=>{})`);
  const result=own.run(command,args,{env:testEnvironment()});
  await waitFor('the phase to start',()=>existsSync(ready));
  held.closer!.cancel!({kind:'signal',signal:'SIGTERM'});
  const ended=await result;
  assert.deepEqual([ended.signal,ended.stopped],['SIGKILL','SIGTERM']);
  assert.deepEqual([timers.armed,timers.fired],[0,1]);
  assert.equal(groups.length,1);assert.equal(groups[0]!.pid,Number(readFileSync(ready,'utf8')),'the group killed is the phase\'s own');
});

for(const [signal,status] of [['SIGINT',130],['SIGTERM',143]] as const)test(`a command stopped by ${signal} passes it on, starts no later phase and exits ${status}`,async t=>{
  const root=testScratch(t,'phase-entry'),entry=join(root,'entry.mjs'),ready=join(root,'ready'),seen=join(root,'seen'),later=join(root,'later');
  const [command,args]=child(ready,`for(const s of ['SIGTERM','SIGINT'])process.on(s,()=>{fs.writeFileSync(${JSON.stringify(seen)},s);process.exit(0);})`);
  writeFileSync(entry,`import {runAsCommand} from ${JSON.stringify(helper)};import {PhaseSequence} from ${JSON.stringify(phases)};
runAsCommand(import.meta.url,async()=>{
 const phases=new PhaseSequence('entry');
 try{
  await phases.run(${JSON.stringify(command)},${JSON.stringify(args)},{env:${JSON.stringify(testEnvironment())}});
  await phases.run('touch',[${JSON.stringify(later)}],{env:${JSON.stringify(testEnvironment())}});
  return phases.stopped?1:0;
 }finally{phases.end();}
});`);
  const entered=spawn(process.execPath,[entry],{env:testEnvironment(),stdio:['ignore','ignore','pipe']});
  let stderr='';entered.stderr.setEncoding('utf8').on('data',(part:string)=>{stderr+=part;});
  const closed=once(entered,'close') as Promise<[number|null,NodeJS.Signals|null]>;
  t.after(async()=>{if(entered.exitCode===null&&entered.signalCode===null){entered.kill('SIGKILL');await closed;}});
  await waitFor('the phase to start',()=>existsSync(ready),{stopped:()=>entered.exitCode===null?undefined:'entry exited: '+stderr});
  // To the command alone: the phase runs in a group of its own.
  entered.kill(signal);
  assert.deepEqual(await closed,[status,null],stderr);
  assert.equal(readFileSync(seen,'utf8'),signal,'the phase received the same signal and drained before the command exited');
  assert.throws(()=>process.kill(Number(readFileSync(ready,'utf8')),0),/ESRCH/,'nothing of the phase outlives the command');
  assert.equal(existsSync(later),false,'no phase started after the stop');
});
