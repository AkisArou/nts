import { spawnTestUnit, startTestUnit, testUserManager } from "./test-unit.ts";
import assert from 'node:assert/strict';
import type {SpawnSyncReturns} from 'node:child_process';
import {existsSync,readFileSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {test} from 'node:test';
import {generatedJavaScript} from './generated-javascript.ts';
import {killedScopedToolingOwner} from './tooling-slice-fixture.ts';
import {bindsToProperties,requireOwnUnit} from './scopes/bound-slice.ts';
import {fixtureEnvironment} from './test-environment.ts';
import {testScratch} from './test-scratch.ts';
import { waitFor } from './test-wait.ts';
import {newToolingSlice,settleToolingSliceDeparture,stopToolingSlice,toolingSliceArgs,toolingSliceDeparture,unitComponent} from './tooling-slice.ts';

const BOUND=new URL('./scopes/bound-slice.ts',import.meta.url),NAMING=new URL('./tooling-slice.ts',import.meta.url),ENTRY=new URL('../differential/command-entry/main.ts',import.meta.url),PUBLISH=new URL('./durable-record.ts',import.meta.url);
const RUNNER=new URL('./tooling-runner.ts',import.meta.url);

test('a killed real runScopedTooling owner leaves its tooling slice inactive',async t=>{
  const result=await killedScopedToolingOwner(testScratch(t,'scoped-owner'),RUNNER,fixtureEnvironment(t));
  assert.match(result.state,/^ActiveState=inactive$/m,JSON.stringify(result));
});

test('a shell outside the user manager gets a named scope command instead of an unbound slice',()=>{
  assert.throws(()=>requireOwnUnit('0::/user.slice/user-1000.slice/session-2.scope'),error=>{
    assert.match(String(error),/tooling slice requires a user-manager scope or service/);
    assert.match(String(error),/systemd-run --user --scope --unit=nts-tooling-r[a-z0-9]{8} -- /);
    return true;
  });
});

test('a failed stop of an absent slice succeeds from its manager properties',()=>{
  const slice='nts-t00000000.slice';
  for(const load of ['loaded','not-found']){
    const calls:string[][]=[];
    stopToolingSlice(slice,(command,args)=>{
      assert.equal(command,'systemctl');calls.push(args);
      return args[1]==='stop' ? systemctlResult({status:1}) : systemctlResult({stdout:`LoadState=${load}\nActiveState=inactive\nControlGroup=\n`});
    });
    assert.deepEqual(calls,[['--user','stop',slice],['--user','show',slice,'-p','LoadState','-p','ActiveState','-p','ControlGroup']]);
  }
});

const systemctlResult=(fields:Partial<SpawnSyncReturns<string>>):SpawnSyncReturns<string>=>
  ({pid:0,output:[],status:0,signal:null,stdout:'',stderr:'',...fields});

test('departure follows the owned empty slice’s stop job within the drain budget', async () => {
  const slice = 'nts-t00000000.slice', group = '/owned/' + slice;
  const active = (job = '') => `LoadState=loaded\nActiveState=active\nControlGroup=${group}\nJob=${job}\n`;
  const stopped = 'LoadState=not-found\nActiveState=inactive\nControlGroup=\nJob=\n';
  const queued = active('17');
  for (const arm of [
    { name: 'stop settles', states: [queued, stopped], job: 'stop', members: 0, departed: true },
    { name: 'stop settles after a missed answer', states: [queued, null, stopped], job: 'stop', members: 0, departed: true },
    { name: 'job left before lookup', states: [queued, stopped], job: null, members: 0, departed: true },
    { name: 'empty job reply', states: [queued, stopped], lookup: { stdout: '' }, members: 0, departed: true },
    { name: 'bus connection reset during job lookup', states: [queued, stopped],
      lookup: { status: 1, stderr: 'Call failed: Connection reset by peer' }, members: 0, departed: true },
    { name: 'job lookup client killed by SIGTERM', states: [queued, stopped],
      lookup: { status: null, signal: 'SIGTERM' }, members: 0, departed: true },
    { name: 'stop canceled', states: [queued, active()], job: 'stop', members: 0, departed: false },
    { name: 'stop still pending at the deadline', states: [queued], job: 'stop', members: 0, departed: true, deadline: true },
    { name: 'unrelated job', states: [queued], job: 'start', members: 0, departed: false },
    { name: 'active with no job', states: [active()], job: null, members: 1, departed: false },
    { name: 'active and empty with no job', states: [active()], job: null, members: 0, departed: false },
    { name: 'missed answer with no job observed', states: [null], job: null, members: 0, departed: false },
  ] as const) {
    let remaining = 20, reads = 0, jobReads = 0;
    const departed = await settleToolingSliceDeparture(slice, {
      group, remaining: () => remaining,
      populated: () => {
        if ('deadline' in arm) remaining = 0;
        return arm.members;
      },
    }, (command, args, options) => {
      assert.equal(options.timeout, 20, arm.name);
      if (command === 'systemctl') {
        assert.deepEqual(args, ['--user', 'show', slice, '-p', 'LoadState', '-p', 'ActiveState', '-p', 'ControlGroup', '-p', 'Job']);
        const stdout = arm.states[reads++];
        assert.notEqual(stdout, undefined, arm.name);
        if (stdout === null) return systemctlResult({ status: 1 });
        return systemctlResult({ stdout });
      }
      assert.equal(command, 'busctl');
      assert.equal(args.at(-1), 'ListJobs');
      jobReads++;
      if ('lookup' in arm && arm.lookup) return systemctlResult(arm.lookup);
      const jobs = arm.job ? [[17, slice, arm.job, 'waiting', '/unit', '/job']] : [];
      return systemctlResult({ stdout: JSON.stringify({ type: 'a(usssoo)', data: [jobs] }) });
    });
    assert.equal(departed, arm.departed, arm.name);
    assert.equal(reads, arm.states.length, arm.name);
    assert.equal(jobReads, arm.states[0] === queued ? 1 : 0, arm.name);
  }
});

test('a stop without stderr names its exit, signal or spawn error when departure is unproven',()=>{
  const slice='nts-t00000000.slice';
  const cases=[
    [systemctlResult({status:3}),/no stderr \(exit status 3\)/],
    [systemctlResult({status:null,signal:'SIGTERM'}),/ended by signal SIGTERM/],
    [systemctlResult({status:null,error:Error('systemctl could not start')}),/spawn error: systemctl could not start/],
  ] as const;
  for(const [stop,why] of cases){
    assert.throws(()=>stopToolingSlice(slice,(_command,args)=>args[1]==='stop' ? stop
      : systemctlResult({stdout:`LoadState=loaded\nActiveState=active\nControlGroup=/${slice}\n`})),why);
  }
});

test('a live slice that refuses a manual stop preserves the systemd error',async t=>{
  const env=fixtureEnvironment(t),slice=newToolingSlice(true,env),owner=`nts-test-slice-refusal-${unitComponent('t')}.service`;
  const ctl=(verb:string,...args:string[])=>testUserManager('systemctl',[verb,...args],{env});
  const fixture=requireOwnUnit();
  try{
    const started=spawnTestUnit(['--collect','--service-type=oneshot','--remain-after-exit','--unit='+owner,...toolingSliceArgs(env,'agent'),
      '--property=BindsTo='+fixture,'--property=After='+fixture,'--','/usr/bin/true'],{env});
    assert.equal(started.status,0,started.stderr);
    assert.match(ctl('show',owner,'-p','ActiveState').stdout,/^ActiveState=active$/m);
    const created=testUserManager('busctl',['call','org.freedesktop.systemd1','/org/freedesktop/systemd1','org.freedesktop.systemd1.Manager',
      'StartTransientUnit','ssa(sv)a(sa(sv))',slice,'fail','4','RefuseManualStop','b','true',
      'CollectMode','s','inactive-or-failed',...bindsToProperties(owner),'0'],{env});
    assert.equal(created.status,0,created.stderr);
    await waitFor('the refusing slice to activate',()=>/^ActiveState=active$/m.test(ctl('show',slice,'-p','ActiveState').stdout),{
      stopped:()=>/^ActiveState=active$/m.test(ctl('show',owner,'-p','ActiveState').stdout)?undefined:'the slice owner stopped',
    });
    const refusal=ctl('stop',slice);
    assert.notEqual(refusal.status,0);
    assert.ok(refusal.stderr.trim());
    assert.throws(()=>stopToolingSlice(slice),error=>{
      assert.ok(String(error).includes(refusal.stderr.trim()),String(error));
      return true;
    });
    assert.equal(toolingSliceDeparture(slice),undefined);
  }finally{
    const stopped=ctl('stop',owner);assert.equal(stopped.status,0,stopped.stderr);
    await waitFor('the refusing slice to stop with its owner',()=>toolingSliceDeparture(slice)==='stopped');
  }
});

for(const ownerKind of ['service','scope'] as const)for(const end of ['return','kill'] as const){
  test(`a ${ownerKind} owner ${end} stops its slice and nested members`,async t=>{
    const root=testScratch(t,'slice-owner'),helper=join(root,'owner.mjs'),created=join(root,'created.json'),ready=join(root,'ready'),closedMarker=join(root,'closed');
    const unit='nts-test-slice-owner-'+unitComponent('t')+'.'+ownerKind,env=fixtureEnvironment(t);
    writeFileSync(helper,generatedJavaScript(`import {existsSync,watch,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {spawnTestUnit} from ${JSON.stringify(new URL('./test-unit.ts',import.meta.url).href)};
import {requireOwnUnit,startBoundSlice} from ${JSON.stringify(BOUND.href)};
import {newToolingSlice,stopToolingSlice} from ${JSON.stringify(NAMING.href)};
import {runAsCommand,registerCommandCloser} from ${JSON.stringify(ENTRY.href)};
import {durableRecord} from ${JSON.stringify(PUBLISH.href)};
const root=${JSON.stringify(root)},slice=newToolingSlice(true),nested=newToolingSlice(true,{NTS_TOOLING_SLICE:slice}),owner=requireOwnUnit(),member=slice.slice(0,-6)+'-member.service',child=nested.slice(0,-6)+'-member.service';
const wait=name=>new Promise(resolve=>{const file=join(root,name),watcher=watch(root,()=>{if(existsSync(file)){watcher.close();resolve();}});if(existsSync(file)){watcher.close();resolve();}});
runAsCommand(import.meta.url,async()=>{
 startBoundSlice(slice,owner,{rank:'agent'});
 registerCommandCloser('owned probe slice',{close:()=>{stopToolingSlice(slice);writeFileSync(join(root,'closed'),'closed');}});
 durableRecord(join(root,'created.json'),{slice,nested,member,child,owner});await wait('attach');
 for(const [unit,parent]of [[member,slice],[child,nested]]){
  const r=spawnTestUnit(['--collect','--quiet','--service-type=exec','--property=LimitCORE=0','--unit='+unit,'--slice='+parent,'/usr/bin/sleep','infinity']);if(r.status!==0)throw Error(r.stderr||r.error?.message);
 }
 writeFileSync(join(root,'ready'),'ready');await wait('finish');
});`));
    let receipt:{slice:string;nested:string;member:string;child:string;owner:string}|undefined;
    const args=['--collect','--quiet','--unit='+unit,...toolingSliceArgs(env,"agent"),...(ownerKind==='scope'?['--scope']:['--wait','--pipe','--service-type=exec','--property=LimitCORE=0']),'--',process.execPath,helper];
    const {ended,stopped:ownerStopped}=startTestUnit(args,{env});
    const show=(name:string)=>testUserManager('systemctl', ['show',name,'-p','ActiveState','-p','BindsTo','-p','After']).stdout;
    try{
      await waitFor('the acquired empty owner slice',()=>existsSync(created),{stopped:ownerStopped});
      receipt=JSON.parse(readFileSync(created,'utf8')) as NonNullable<typeof receipt>;
      assert.equal(receipt.owner,unit);
      assert.match(show(receipt.slice),/^ActiveState=active$/m,'an empty start must survive before the first member');
      assert.ok(show(receipt.slice).split('\n').some(line=>line.startsWith('BindsTo=')&&line.slice(8).split(' ').includes(unit)));
      writeFileSync(join(root,'attach'),'attach');
      await waitFor('both real member units',()=>existsSync(ready),{stopped:ownerStopped});
      const stopped=testUserManager('systemctl', ['stop',receipt.member]);assert.equal(stopped.status,0,stopped.stderr);
      assert.match(show(receipt.slice),/^ActiveState=active$/m,'a nested member keeps its parent alive');
      assert.match(show(receipt.nested),/^ActiveState=active$/m);
      if(end==='return')writeFileSync(join(root,'finish'),'finish');
      else{
        const killed=testUserManager('systemctl', ['kill','--kill-whom=all','--signal=SIGKILL',unit]);assert.equal(killed.status,0,killed.stderr);
      }
      const {status,stdout,stderr}=await ended,output=stdout+stderr;
      if(end==='return')assert.equal(status,0,output);else assert.notEqual(status,0,output);
      const owned=receipt;
      await waitFor('all owned slices and member units to stop',()=>[owned.slice,owned.nested,owned.child].every(name=>/^ActiveState=inactive$/m.test(show(name))));
      assert.equal(existsSync(closedMarker),end==='return','a killed owner never runs its closer');
    }finally{
      testUserManager('systemctl', ['stop',unit]);
      if(receipt)stopToolingSlice(receipt.slice);
      await ended;
    }
  });
}

// #1369: a slice started deep below a rank slice once created each missing
// ancestor implicitly, bound to nothing, and left it loaded for ever.
for(const end of ['stop','kill'] as const)test(`a slice chain started from its top leaves nothing in its own subtree when its owner ${end==='stop'?'stops it':'is killed'}, and a deep start is refused before it creates anything`,async t=>{
  const root=testScratch(t,'slice-chain'),helper=join(root,'chain.mjs'),created=join(root,'created.json');
  const unit='nts-test-slice-chain-'+unitComponent('t')+'.service',env=fixtureEnvironment(t);
  writeFileSync(helper,generatedJavaScript(`import {existsSync,watch,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {requireOwnUnit,startBoundSlice} from ${JSON.stringify(BOUND.href)};
import {childSlice,newToolingSlice,stopToolingSlice,unitComponent} from ${JSON.stringify(NAMING.href)};
import {runAsCommand} from ${JSON.stringify(ENTRY.href)};
import {durableRecord} from ${JSON.stringify(PUBLISH.href)};
const root=${JSON.stringify(root)},owner=requireOwnUnit(),top=newToolingSlice(true);
const chain=[unitComponent('r'),'w',unitComponent('c'),'w5',unitComponent('t')].reduce((slices,component)=>[...slices,childSlice(slices.at(-1),component)],[top]);
const wait=name=>new Promise(resolve=>{const file=join(root,name),watcher=watch(root,()=>{if(existsSync(file)){watcher.close();resolve();}});if(existsSync(file)){watcher.close();resolve();}});
runAsCommand(import.meta.url,async()=>{
 let refusal='';
 try{startBoundSlice(chain.at(-1),owner);}catch(error){refusal=String(error);}
 chain.forEach((slice,at)=>startBoundSlice(slice,at?chain[at-1]:owner,{rank:'agent'}));
 durableRecord(join(root,'created.json'),{chain,refusal});await wait('finish');
 stopToolingSlice(top);
});`));
  const args=['--collect','--quiet','--unit='+unit,...toolingSliceArgs(env,'agent'),'--wait','--pipe','--service-type=exec','--property=LimitCORE=0','--',process.execPath,helper];
  const {ended,stopped}=startTestUnit(args,{env});
  // Every slice in this test's own subtree: their names carry its top's.
  const subtree=(top:string)=>testUserManager('systemctl',['list-units','--all','--plain','--no-legend','--type=slice',top.slice(0,-6)+'*']).stdout
    .split('\n').map(line=>line.trim().split(/\s+/)[0]!).filter(name=>name===top||name.startsWith(top.slice(0,-6)+'-'));
  let receipt:{chain:string[];refusal:string}|undefined;
  try{
    await waitFor('the chain started from its top',()=>existsSync(created),{stopped});
    receipt=JSON.parse(readFileSync(created,'utf8')) as NonNullable<typeof receipt>;
    assert.match(receipt.refusal,/would leave .* created implicitly, bound to nothing/);
    assert.deepEqual(subtree(receipt.chain[0]!).sort(),[...receipt.chain].sort(),'the refused start created nothing');
    if(end==='stop')writeFileSync(join(root,'finish'),'finish');
    else{const killed=testUserManager('systemctl',['kill','--kill-whom=all','--signal=SIGKILL',unit]);assert.equal(killed.status,0,killed.stderr);}
    const {status,stdout,stderr}=await ended;
    if(end==='stop')assert.equal(status,0,stdout+stderr);else assert.notEqual(status,0,stdout+stderr);
    const top=receipt.chain[0]!;
    await waitFor('no slice left in the subtree',()=>subtree(top).length===0);
  }finally{
    testUserManager('systemctl',['stop',unit]);
    if(receipt)stopToolingSlice(receipt.chain[0]!);
    await ended;
  }
});
