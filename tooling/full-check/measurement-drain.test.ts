import { spawnTestUnit, startTestUnit, testUserManager } from "../gate/test-unit.ts";
import assert from 'node:assert/strict';
import {randomUUID} from 'node:crypto';
import {existsSync,mkdirSync,readdirSync,readFileSync,writeFileSync} from 'node:fs';
import {basename,join} from 'node:path';
import {fileURLToPath} from 'node:url';
import {test} from 'node:test';
import {GateResource} from '../gate/gate-resource.ts';
import {generatedJavaScript} from '../gate/generated-javascript.ts';
import {hostEnvironment} from '../gate/host-environment.ts';
import {hostObservations} from '../gate/host-observations.ts';
import {ownMemory} from '../gate/test-memory.ts';
import {ACCEPTED_BASE} from '../gate/accepted-revision-data.ts';
import { waitFor, TEST_HANG_MS } from '../gate/test-wait.ts';
import {nodeInstallation} from '../gate/toolchain-fixture.ts';
import {newToolingSlice,stopToolingSlice,toolingSliceArgs} from '../gate/tooling-slice.ts';
import {fixtureToolingSlice} from '../gate/tooling-slice-fixture.ts';
import {fixtureEnvironment} from '../gate/test-environment.ts';
import {testScratch} from '../gate/test-scratch.ts';
import {scratchRepo} from '../landing/scratch-repo.ts';
import {candidateEnvironmentFixture} from './run-environment-fixture.ts';
import {layout} from './state.ts';
import {MEASUREMENT_HOLD,MEASUREMENT_INTERRUPTION,readMeasurementProgress} from './measure-command.ts';
import {historyFile,readCostHistory,writeCostHistory} from '../gate/step-scheduling.ts';
import {OOM_SCORE,oomScoreProperty,RANK_SLICES,type Priority} from '../gate/ranks.ts';

for(const target of ['controller','scope'] as const)test(`a named ${target} stop interrupts an active synchronous pinned measurement`,async t=>{
  const repo=scratchRepo(t,'full-check-active-stop'),paths=layout(repo.dir),installations=join(repo.dir,'installed');
  candidateEnvironmentFixture(repo.root);
  nodeInstallation(installations,process.versions.node,join(repo.dir,'nodes.jsonl'));
  const ready=join(repo.dir,'active.json'),outcome=join(repo.dir,'interrupted.json');
  const body=generatedJavaScript(`import {writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {MessageChannel} from 'node:worker_threads';
import {durableRecord} from ${JSON.stringify(new URL('../gate/durable-record.ts',import.meta.url).href)};
import {requireOwnUnit} from ${JSON.stringify(new URL('../gate/scopes/bound-slice.ts',import.meta.url).href)};
import {runAsCommand,registerCommandCloser} from ${JSON.stringify(new URL('../differential/command-entry/main.ts',import.meta.url).href)};
runAsCommand(import.meta.url,async()=>{
  const {port1,port2}=new MessageChannel();
  port1.ref();
  registerCommandCloser('active measurement child',{close:()=>{
    port1.close();port2.close();writeFileSync(${JSON.stringify(ready)}+'.closed','closed');
  }});
  const run=process.env.NTS_GATE_RUN_DIR;
  durableRecord(join(run,'summary.json'),{schema:1,identities:{commit:process.argv[2]},environment:{canonical:true},
    verdict:'green',interrupted:null,scope_cleanup:{state:'complete'},steps:[{name:'tooling',verdict:'PASS'}]});
  durableRecord(join(run,'run-lifecycle.json'),{version:1,events:2,running:[]});
  durableRecord(${JSON.stringify(ready)},{slice:process.env.NTS_TOOLING_SLICE,scope:requireOwnUnit(),acceptedBase:process.env[${JSON.stringify(ACCEPTED_BASE)}]});
  await new Promise(()=>{});
});`);
  const script=`#!/bin/sh
if [ -n "$NTS_GATE_SETUP_ONLY" ];then
  mkdir -p "$NTS_GATE_TREE"
  git --no-optional-locks archive "$1" | tar -x -C "$NTS_GATE_TREE"
  exit 0
fi
[ "$1" = --environment-ready ] && shift
exec node "$NTS_GATE_TREE/subject.ts" "$1"
`;
  repo.git(['add','-f','tooling','.tool-versions']);repo.git(['commit','-qm','private active-stop environment']);
  const commit=repo.commit({'tooling/gate/pinned.sh':script,'subject.ts':body},'active measurement');
  repo.commit({'new-main':'advance main before measuring the selected commit'},'advance main');
  const file=join(repo.dir,'controller.mjs'),fixtureSlice=fixtureToolingSlice(t).slice;
  const owned={...ownMemory(join(repo.dir,'machine')),NTS_TOOLING_SLICE:fixtureSlice};
  const env={...hostEnvironment(repo.env),HOME:repo.dir,...owned};
  writeFileSync(file,generatedJavaScript(`import {durableRecord} from ${JSON.stringify(new URL('../gate/durable-record.ts',import.meta.url).href)};
import {pinnedGate} from ${JSON.stringify(new URL('./measure.ts',import.meta.url).href)};
import {waitForControllerCycle} from ${JSON.stringify(new URL('./service.ts',import.meta.url).href)};
import {runAsCommand} from ${JSON.stringify(new URL('../differential/command-entry/main.ts',import.meta.url).href)};
runAsCommand(import.meta.url,async()=>{
  const result=pinnedGate(${JSON.stringify(paths)},${JSON.stringify(repo.root)},console.log,{nodeInstallations:${JSON.stringify(installations)},env:${JSON.stringify(env)},owned:${JSON.stringify(owned)}}).run(${JSON.stringify(commit)},['tooling'],'core');
  durableRecord(${JSON.stringify(outcome)},result);
  await waitForControllerCycle(60_000);
});`));
  const unit='nts-test-controller-active-'+randomUUID();let output='';
  const {child,ended,stopped:unitStopped}=startTestUnit(['--wait','--pipe','--collect','--unit='+unit,
    '-p','KillMode=control-group','-p',`TimeoutStopSec=${TEST_HANG_MS}ms`,
    '-p','LimitCORE=0','-p','CPUWeight=20',
    '--','taskset','-c','0-3,6-31',process.execPath,file],{env:repo.env});
  child.stdout.on('data',bytes=>output+=bytes);child.stderr.on('data',bytes=>output+=bytes);
  let slice:string|undefined;
  try{
    await waitFor('the actual pinned measurement to enter its body',()=>existsSync(ready),{
      stopped:()=>{const ended=unitStopped();return existsSync(outcome)?readFileSync(outcome,'utf8')+output:ended;},
    });
    const membership=JSON.parse(readFileSync(ready,'utf8')) as {slice:string;scope:string;acceptedBase:string};
    assert.equal(membership.acceptedBase,commit);
    slice=membership.slice;
    const active=testUserManager('systemctl', ['show',slice,'-p','ActiveState']);
    assert.equal(active.status,0,active.stderr);
    assert.match(active.stdout,/^ActiveState=active$/m,'the measurement owns a live slice');
    const stopped=testUserManager('systemctl', ['stop',target==='controller'?unit:membership.scope]);assert.equal(stopped.status,0,stopped.stderr);
    if(target==='scope'){
      await waitFor('the measurement to record the candidate launcher signal',()=>existsSync(outcome),{stopped:unitStopped});
      const controllerStopped=testUserManager('systemctl',['stop',unit]);assert.equal(controllerStopped.status,0,controllerStopped.stderr);
    }
    assert.equal((await ended).status,143,output);
    assert.equal(readFileSync(ready+'.closed','utf8'),'closed','the measured child drains on the unit stop');
    const result=JSON.parse(readFileSync(outcome,'utf8')) as {verdict:string;reason:string;steps:unknown;run:string};
    assert.equal(result.verdict,'interrupted');
    assert.match(result.reason,/signal SIGTERM/);
    if(target==='scope')assert.equal(result.reason,`measurement scope ${membership.scope} ended by signal SIGTERM`);
    assert.deepEqual(result.steps,{});
    assert.equal(readFileSync(join(result.run,MEASUREMENT_INTERRUPTION),'utf8').trim(),result.reason);
    assert.equal(readMeasurementProgress(result.run)?.live,false);
    const state=testUserManager('systemctl', ['show',slice,'-p','ActiveState']);
    assert.match(state.stdout,/^ActiveState=inactive$/m,'the owned measurement slice stops with its controller');
    console.log('active measurement stop drained '+unit+'; controller exit143; interruption recorded; slice inactive');
    const lock=GateResource.tryAcquire(paths.tree+'.lock');assert.ok(lock,'synchronous launch releases its tree lock');lock.close();
    assert.doesNotMatch(output,/wedged drain|timed out|Killing/);
  }finally{
    testUserManager('systemctl', ['stop',unit]);if(slice)stopToolingSlice(slice);await ended;
  }
});

function measureCommand(run:string,env:NodeJS.ProcessEnv,payload:readonly string[],rank:Priority='agent',parentRank?:Priority,
  history:string|null=env.NTS_GATE_COSTS_DIR!){
  const slice=newToolingSlice(true,env,rank);mkdirSync(run);
  mkdirSync(env.NTS_GATE_COSTS_DIR!,{recursive:true});
  const command=fileURLToPath(new URL('./measure-command.ts',import.meta.url));
  // The user manager starts a service with its own environment.
  const setenv=Object.entries(env).flatMap(([name,value])=>value===undefined?[]:[`--setenv=${name}=${value}`]);
  return spawnTestUnit(['--wait','--pipe','--collect','--unit=nts-test-measure-exit-'+randomUUID(),...toolingSliceArgs(env,parentRank??rank),
    ...(parentRank===undefined?[]:[`--property=${oomScoreProperty(parentRank)}`]),
    '--property=LimitCORE=0',...setenv,
    '--',process.execPath,command,'60','none','none',run,slice,rank,'full-check-drain',
    ...(history===null?[]:[`--history=${history}`]),...payload],{env});
}

test('a measurement requires an explicit, existing history directory before starting the scope',t=>{
  const root=testScratch(t,'measurement-missing-history');
  const env=fixtureEnvironment(t,ownMemory(join(root,'machine')));
  const missing=join(root,'missing-history');
  for(const [name,history,reason] of [
    ['omitted',null,'full check full-check-drain: missing or invalid --history'],
    ['missing',missing,`full check full-check-drain scheduling history ${missing}: directory unavailable`],
  ] as const){
    const result=measureCommand(join(root,name),env,['sh','-c','printf "scope ran"'],'agent',undefined,history);
    assert.equal(result.status,1,result.stderr);
    assert.ok(result.stderr.includes(reason),result.stderr);
    assert.equal(result.stdout,'');
    assert.equal(readMeasurementProgress(join(root,name)),null);
  }
});

for(const rank of ['full-check','culprit-search'] as const)test(`a rooted ${rank} measurement places the scope at its destination's OOM rank`,t=>{
  const root=testScratch(t,'measurement-oom'),env=fixtureEnvironment(t,{...ownMemory(join(root,'machine')),NTS_TOOLING_SLICE:undefined});
  const probe=generatedJavaScript(`import {readOomScore} from ${JSON.stringify(new URL('../gate/ranks.ts',import.meta.url).href)};
import {fixtureCgroup} from ${JSON.stringify(new URL('../gate/test-cgroup-members.ts',import.meta.url).href)};
process.stdout.write([readOomScore(),fixtureCgroup()].join("\\n"));`);
  const result=measureCommand(join(root,'run'),env,[process.execPath,'--input-type=module','-e',probe],rank,'full-check');
  assert.equal(result.status,0,result.stderr);
  const [score,group]=result.stdout.trim().split('\n');
  assert.equal(Number(score),OOM_SCORE[rank]);
  assert.ok(group?.includes(`/${RANK_SLICES[rank]}/`),result.stdout);
  t.diagnostic(result.stdout.trim());
});

test('ordinary shell exits 130 and 143 finish the scope without an interruption receipt',t=>{
  const root=testScratch(t,'measurement-numeric-exits'),{slice: parent}=fixtureToolingSlice(t);
  const env=fixtureEnvironment(t,{...ownMemory(join(root,'machine')),NTS_TOOLING_SLICE:parent});
  for(const status of [130,143]){
    const run=join(root,String(status)),result=measureCommand(run,env,['sh','-c',`exit ${status}`]);
    assert.equal(result.status,status,result.stderr);
    const progress=readMeasurementProgress(run);
    assert.ok(progress);
    assert.equal(progress.live,false);
    assert.equal(progress.updated_at,'1970-01-01T00:00:00.000Z','the measurement used the fixture wall clock');
    assert.equal(existsSync(join(run,MEASUREMENT_HOLD)),false);
    assert.equal(existsSync(join(run,MEASUREMENT_INTERRUPTION)),false);
  }
});

test('a measurement fixture missing its machine line fails before starting the scope',t=>{
  const root=testScratch(t,'measurement-missing-line'),{slice: parent}=fixtureToolingSlice(t);
  const env=fixtureEnvironment(t,{...ownMemory(join(root,'machine')),NTS_TOOLING_SLICE:parent,NTS_MEMORY_LEDGER:undefined});
  const run=join(root,'run'),result=measureCommand(run,env,['sh','-c','printf "scope ran"']);
  assert.equal(result.status,1,result.stderr);
  assert.match(result.stderr,/fixture line capability missing: NTS_MEMORY_LEDGER/);
  assert.equal(result.stdout,'');
});

test('a measured run is one started job of the machine line under its kind, measured as its slice, and its peak joins the kind',t=>{
  const root=testScratch(t,'measurement-registered'),{slice: parent}=fixtureToolingSlice(t);
  const machine=join(root,'machine'),sampledPeak=96*2**20;
  const memory=ownMemory(machine,{clock:{kind:'fixed',now:0}});
  const env=fixtureEnvironment(t,{...memory,NTS_TOOLING_SLICE:parent});
  const history=join(root,'selected-history'), file=historyFile({NTS_GATE_COSTS_DIR:history});
  const key='full-check-drain', previousPeak=192*2**20;
  assert.equal(writeCostHistory(file,{jobs:[{key,peak:previousPeak}]}),undefined);
  // Only the measured slice acquires charge. The sampler sees zero or 96 MiB,
  // so its first nonzero reading clears memory-watch.ts's 64 MiB publish step.
  const hold=join(root,'hold.mjs');
  writeFileSync(hold,generatedJavaScript(`import assert from 'node:assert/strict';
import {readdirSync,readFileSync} from 'node:fs';
import {dirname,join} from 'node:path';
import {fixtureCgroup} from ${JSON.stringify(new URL('../gate/test-cgroup-members.ts',import.meta.url).href)};
import {ownMemory} from ${JSON.stringify(new URL('../gate/test-memory.ts',import.meta.url).href)};
import {waitForPublishedFile} from ${JSON.stringify(new URL('../gate/test-wait.ts',import.meta.url).href)};
const dir=join(process.env.NTS_MEMORY_LEDGER,'started'),entries=readdirSync(dir).filter(name=>name.endsWith('.json'));
assert.equal(entries.length,1);
const [entry]=entries,slice=dirname(fixtureCgroup());
const registration=readFileSync(join(dir,entry),'utf8');
assert.equal(JSON.parse(registration).measure.cgroup,slice);
process.stdout.write(registration.trim()+'\\n');
ownMemory(${JSON.stringify(machine)},{resident:{kind:'fixed',defaultBytes:0,cgroups:{[slice]:${sampledPeak}}}});
const file=join(dir,entry.replace(/\\.json$/,'.peak'));
await waitForPublishedFile('sampler sidecar',file).catch(error=>{
  throw new Error('sampler sidecar never published: '+file,{cause:error});
});
assert.equal(Number(readFileSync(file,'utf8')),${sampledPeak});
`));
  const run=join(root,'run'),result=measureCommand(run,env,[process.execPath,hold],'agent',undefined,history);
  assert.equal(result.status,0,result.stderr+result.stdout);
  const entries=result.stdout.trim().split('\n').filter(Boolean).map(line=>JSON.parse(line));
  assert.equal(entries.length,1,result.stdout);
  const [entry]=entries;
  assert.deepEqual([entry.key,entry.rank,entry.what,entry.peakBytes],[key,'agent',`full check run ${run}`,previousPeak]);
  assert.match(entry.measure.cgroup,/\/nts-[^/]+\.slice$/,'measured as its slice once the slice exists');
  // A disk wait's resume rejoins the line at this place: the slice's rewrite keeps the one its start committed.
  assert.deepEqual([entry.place?.arrived,entry.place?.pid],[hostObservations(memory).wallNow(),entry.owner.pid],`the entry keeps its start's place, on the run's owned clock: ${JSON.stringify(entry)}`);
  // Read the files directly, since line readers prune entries whose owners have exited.
  assert.deepEqual(readdirSync(join(memory.NTS_MEMORY_LEDGER,'started')),[],'the run removed its registration and sampler sidecar');
  const slice=basename(entry.measure.cgroup);
  const state=testUserManager('systemctl',['show',slice,'--all','-p','ActiveState','-p','ControlGroup']);
  assert.equal(state.status,0,state.stderr);
  assert.match(state.stdout,/^ActiveState=inactive$/m,`the measured slice drained before the run returned: ${state.stdout}`);
  assert.match(state.stdout,/^ControlGroup=$/m,`the measured slice released its cgroup: ${state.stdout}`);
  const kept=readCostHistory(file).jobs.get(key);
  assert.equal(kept?.observations.length,2,result.stderr);
  assert.equal(kept?.observations[1]?.peak,sampledPeak,JSON.stringify(kept));
  assert.equal(readCostHistory(historyFile(memory)).jobs.has(key),false);
});

// #1802: whether a run's peak is possible is decided on the machine its own
// observations describe, never on the host's: the history it records into
// names no machine. Each fixture's MemTotal puts its peak on the other side of
// any host's: 2 TiB is kept on a 4 TiB machine, 12 GiB is refused on an 8 GiB one.
for(const [name,totalGiB,peakGiB,kept] of [['kept',4096,2048,true],['refused',8,12,false]] as const)
  test(`a measured run's peak is kept or refused by its own machine's memory, never the host's: ${name}`,t=>{
    const root=testScratch(t,`measurement-possible-${name}`),{slice: parent}=fixtureToolingSlice(t);
    const memory=ownMemory(join(root,'machine'),{totalKiB:totalGiB*2**20,availableKiB:totalGiB*2**20,resident:{kind:'fixed',defaultBytes:peakGiB*2**30}});
    const env=fixtureEnvironment(t,{...memory,NTS_TOOLING_SLICE:parent});
    const history=join(root,'selected-history'),file=historyFile({NTS_GATE_COSTS_DIR:history});
    mkdirSync(history);
    const result=measureCommand(join(root,'run'),env,['sh','-c','exit 0'],'agent',undefined,history);
    assert.equal(result.status,0,result.stderr);
    const peaks=readCostHistory(file).jobs.get('full-check-drain')?.observations.map(row=>row.peak)??[];
    if(kept)assert.deepEqual(peaks,[peakGiB*2**30],result.stderr);
    else{
      assert.deepEqual(peaks,[],result.stderr);
      assert.ok(result.stderr.includes(`full-check-drain's peak is not in its history: ${peakGiB}.0 GiB is above the machine's ${totalGiB}.0 GiB`),result.stderr);
    }
  });
