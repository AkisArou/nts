import assert from 'node:assert/strict';
import {spawn} from 'node:child_process';
import {randomUUID} from 'node:crypto';
import {existsSync,readFileSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {test} from 'node:test';
import {GateResource} from '../gate/gate-resource.ts';
import {generatedJavaScript} from '../gate/generated-javascript.ts';
import {hostEnvironment} from '../gate/host-environment.ts';
import {ownMemory} from '../gate/test-memory.ts';
import {spawnTest,waitFor} from '../gate/test-wait.ts';
import {nodeInstallation} from '../gate/toolchain-fixture.ts';
import {stopToolingSlice} from '../gate/tooling-slice.ts';
import {fixtureToolingSlice} from '../gate/tooling-slice-fixture.ts';
import {scratchRepo} from '../landing/scratch-repo.ts';
import {candidateEnvironmentFixture} from './run-environment-fixture.ts';
import {layout} from './state.ts';

test('a named controller stop interrupts an active synchronous pinned measurement',async t=>{
  const repo=scratchRepo(t,'full-check-active-stop'),paths=layout(repo.dir),installations=join(repo.dir,'installed');
  candidateEnvironmentFixture(repo.root);
  nodeInstallation(installations,process.versions.node,join(repo.dir,'nodes.jsonl'));
  const ready=join(repo.dir,'active.json'),outcome=join(repo.dir,'interrupted.json');
  const body=generatedJavaScript(`import {writeFileSync} from 'node:fs';
import {MessageChannel} from 'node:worker_threads';
import {durableRecord} from ${JSON.stringify(new URL('../gate/durable-record.ts',import.meta.url).href)};
import {runAsCommand,registerCommandCloser} from ${JSON.stringify(new URL('../differential/command-entry/main.ts',import.meta.url).href)};
runAsCommand(import.meta.url,async()=>{
  const {port1,port2}=new MessageChannel();
  port1.ref();
  registerCommandCloser('active measurement child',{close:()=>{
    port1.close();port2.close();writeFileSync(${JSON.stringify(ready)}+'.closed','closed');
  }});
  durableRecord(${JSON.stringify(ready)},{slice:process.env.NTS_TOOLING_SLICE});
  await new Promise(()=>{});
});`);
  const script=`#!/bin/sh
if [ -n "$NTS_GATE_SETUP_ONLY" ];then
  mkdir -p "$NTS_GATE_TREE"
  git --no-optional-locks archive "$1" | tar -x -C "$NTS_GATE_TREE"
  exit 0
fi
[ "$1" = --environment-ready ] && shift
exec node "$NTS_GATE_TREE/subject.ts"
`;
  repo.git(['add','-f','tooling','.tool-versions']);repo.git(['commit','-qm','private active-stop environment']);
  const commit=repo.commit({'tooling/gate/pinned.sh':script,'subject.ts':body},'active measurement');
  const file=join(repo.dir,'controller.mjs'),fixtureSlice=fixtureToolingSlice(t).slice;
  const env={...hostEnvironment(repo.env),HOME:repo.dir,NTS_TOOLING_SLICE:fixtureSlice};
  const owned={...ownMemory(join(repo.dir,'machine')),NTS_TOOLING_SLICE:fixtureSlice};
  writeFileSync(file,generatedJavaScript(`import {durableRecord} from ${JSON.stringify(new URL('../gate/durable-record.ts',import.meta.url).href)};
import {pinnedGate} from ${JSON.stringify(new URL('./measure.ts',import.meta.url).href)};
import {waitForControllerCycle} from ${JSON.stringify(new URL('./service.ts',import.meta.url).href)};
import {runAsCommand} from ${JSON.stringify(new URL('../differential/command-entry/main.ts',import.meta.url).href)};
runAsCommand(import.meta.url,async()=>{
  const result=pinnedGate(${JSON.stringify(paths)},${JSON.stringify(repo.root)},console.log,{nodeInstallations:${JSON.stringify(installations)},env:${JSON.stringify(env)},owned:${JSON.stringify(owned)}}).run(${JSON.stringify(commit)},['tooling'],'core');
  durableRecord(${JSON.stringify(outcome)},result);
  await waitForControllerCycle(60_000);
});`));
  const unit='nts-test-controller-active-'+randomUUID();let output='',ended=false;
  const child=spawn('systemd-run',['--user','--wait','--pipe','--collect','--unit='+unit,
    '-p','KillMode=control-group','-p','TimeoutStopSec=120s','-p','RuntimeMaxSec=180s',
    '-p','LimitCORE=0','-p','Nice=19','-p','CPUWeight=20',
    '--','taskset','-c','0-3,6-31',process.execPath,file],{env:repo.env,stdio:['ignore','pipe','pipe']});
  child.stdout.on('data',bytes=>output+=bytes);child.stderr.on('data',bytes=>output+=bytes);
  const closed=new Promise<number|null>((resolve,reject)=>{child.once('error',reject);child.once('close',code=>{ended=true;resolve(code);});});
  let slice:string|undefined;
  try{
    await waitFor('the actual pinned measurement to enter its body',()=>existsSync(ready),{
      stopped:()=>existsSync(outcome)?readFileSync(outcome,'utf8')+output:ended?output:undefined,
    });
    slice=(JSON.parse(readFileSync(ready,'utf8')) as {slice:string}).slice;
    const active=spawnTest('systemctl',['--user','show',slice,'-p','ActiveState'],{encoding:'utf8'});
    assert.equal(active.status,0,active.stderr);
    assert.match(active.stdout,/^ActiveState=active$/m,'the measurement owns a live slice');
    const stopped=spawnTest('systemctl',['--user','stop',unit],{encoding:'utf8'});assert.equal(stopped.status,0,stopped.stderr);
    assert.equal(await closed,143,output);
    assert.equal(readFileSync(ready+'.closed','utf8'),'closed','the measured child drains on the unit stop');
    assert.equal((JSON.parse(readFileSync(outcome,'utf8')) as {verdict:string}).verdict,'held','interruption never becomes a product verdict');
    const state=spawnTest('systemctl',['--user','show',slice,'-p','ActiveState'],{encoding:'utf8'});
    assert.match(state.stdout,/^ActiveState=inactive$/m,'the owned measurement slice stops with its controller');
    console.log('active measurement stop drained '+unit+'; controller exit143; interrupted verdict held; slice inactive');
    const lock=GateResource.tryAcquire(paths.tree+'.lock');assert.ok(lock,'synchronous launch releases its tree lock');lock.close();
    assert.doesNotMatch(output,/wedged drain|timed out|Killing/);
  }finally{
    spawnTest('systemctl',['--user','stop',unit],{encoding:'utf8'});if(slice)stopToolingSlice(slice);await closed;
  }
});
