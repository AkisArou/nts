import { startTestUnit, testUserManager } from "./test-unit.ts";
import {gateFixtureMemory,writeGateFixtureScript} from './fixed-members-fixture.ts';
import {declareOwnMembers} from './test-cgroup-members.ts';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import {existsSync,mkdirSync,readFileSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {test,type TestContext} from 'node:test';
import {randomUUID} from 'node:crypto';
import {copyModuleClosure} from './module-closure-fixture.ts';
import {gateEnvironment} from './canonical-environment.ts';
import {fixtureEnvironment} from './test-environment.ts';
import {hostEnvironment} from './host-environment.ts';
import {testScratch} from './test-scratch.ts';
import {waitFor} from './test-wait.ts';
import {ownMemory} from './test-memory.ts';
import {lineView} from './live-admission.ts';
import {historyFile,writeCostHistory} from './step-scheduling.ts';
import {toolingSliceArgs} from './tooling-slice.ts';
import {generatedJavaScript} from './generated-javascript.ts';
import {durableRecord} from './durable-record.ts';

const GiB=2**30;
const source=new URL('./',import.meta.url);

function start(t:TestContext,root:string,env:NodeJS.ProcessEnv,entry:string,args:string[]=[]){
  const unit='nts-test-tooling-files-'+randomUUID(),membersEntry=join(root,'membership-entry.mjs');
  writeFileSync(membersEntry,generatedJavaScript(`import{declareOwnMembers}from ${JSON.stringify(new URL('./test-cgroup-members.ts',source).href)};declareOwnMembers(process.env,[process.pid]);`));
  const {child,ended,stopped}=startTestUnit(['--collect','--wait','--pipe','--quiet','--unit='+unit,...toolingSliceArgs(env,'agent'),
    '-p','CPUWeight=20','-p','CPUAffinity=0-3 6-31','-p','LimitCORE=0',
    '--working-directory='+root,...Object.entries(env).filter((row):row is [string,string]=>row[1]!==undefined).map(([key,value])=>'--setenv='+key+'='+value),
    process.execPath,'--import',membersEntry,entry,...args],{env:fixtureEnvironment(t)});
  if(child.pid)declareOwnMembers(env,[process.pid,child.pid]);
  let output='';child.stdout.on('data',part=>output+=part);child.stderr.on('data',part=>output+=part);
  t.after(async()=>{testUserManager('systemctl', ['stop',unit], { env:fixtureEnvironment(t) });await ended;});
  const closed=ended.then(result=>result.status);void closed.catch(()=>{});
  return {closed,output:()=>output,stopped};
}

test('a real tooling step runs each file in its own leased worker, publishes its cost, hands it no step telemetry, and leaves a nested runner its own line',async t=>{
  const own=testScratch(t,'tooling-file-wiring'),root=join(own,'repo'),run=join(own,'run'),target=join(own,'target'),gate=join(root,'tooling/gate'),home=join(own,'home');mkdirSync(home);
  copyModuleClosure(['tooling/gate/run.mjs','tooling/gate/tooling-runner.ts','tooling/gate/test-cgroup-members.ts','tooling/gate/test-environment.ts','tooling/gate/test-wait.ts','tooling/gate/test-unit.ts','tooling/gate/durable-record.ts'],root);
  const receipt=join(own,'observed.json');
  const listed=spawnSync('sh',[new URL('./all.sh',source).pathname,'--list'],{env:fixtureEnvironment(t),encoding:'utf8'});
  assert.equal(listed.status,0,listed.stderr);
  const independent={root:join(own,'nested-repo'),run:join(own,'nested-run'),target:join(own,'nested-target'),marker:join(own,'nested-marker.json'),memory:gateFixtureMemory(join(own,'nested-memory'),join(own,'nested-repo'))};
  {
    copyModuleClosure(['tooling/gate/run.mjs'],independent.root);
    mkdirSync(join(independent.target,'release'),{recursive:true});writeFileSync(join(independent.target,'release/nts'),'#!/bin/sh\nexit 0\n',{mode:0o755});
    const observe=`const fs=require('node:fs');if(process.env.NTS_MEMORY_LEDGER!==${JSON.stringify(independent.memory.NTS_MEMORY_LEDGER)})throw Error('nested runner escaped its supplied line');fs.writeFileSync(${JSON.stringify(independent.marker)},JSON.stringify({ledger:process.env.NTS_MEMORY_LEDGER,job:process.env.NTS_MACHINE_JOB}));`;
    writeFileSync(join(independent.root,'tooling/gate/nested-marker.mjs'),generatedJavaScript(observe.replace("const fs=require('node:fs');","import fs from 'node:fs';")));
    writeGateFixtureScript(join(independent.root,'tooling/gate/all.sh'),`#!/bin/sh\nif [ "$1" = --list ]; then\ncat <<'NAMES'\n${listed.stdout.trim()}\nNAMES\nelse\nnode tooling/gate/nested-marker.mjs\nfi\n`);
  }
  const paths=['tooling/first.test.mjs','tooling/second.test.mjs'];
  // Explicit live kernel wiring; admission still uses the complete supplied
  // fixture below. The production owner alone reads the child scope's group.
  const observeCgroup='import{hostObservations}from '+JSON.stringify(join(gate,'host-observations.ts'))+';process.stdout.write(hostObservations({}).ownCgroup());';
  const nestedControl=`const own=${JSON.stringify(independent)};
const before=lineView(process.env.NTS_MEMORY_LEDGER).started.map(row=>row.id).sort();
const env=gateEnvironment(fixtureEnvironment(t,{NTS_ORACLE_DEPENDENCIES:undefined}),{run:own.run,owned:{...own.memory,CARGO_TARGET_DIR:own.target}}).env;
if(env.NTS_MEMORY_LEDGER===process.env.NTS_MEMORY_LEDGER||env.NTS_MACHINE_JOB)throw Error('nested runner inherited the outer job');
const unit='nts-test-file-nested-'+randomUUID();t.after(()=>testUserManager('systemctl',['stop',unit]));
const command=fixedMembersUnitCommand([process.execPath,own.root+'/tooling/gate/run.mjs','format']);
const child=spawnTestUnit(['--collect','--wait','--pipe','--quiet','--unit='+unit,...toolingSliceArgs(process.env,'agent'),'-p','CPUWeight=20','-p','LimitCORE=0','--working-directory='+own.root,...Object.entries(env).filter(([,value])=>value!==undefined).map(([key,value])=>'--setenv='+key+'='+value),...command]);
if(child.status!==0)throw Error(child.stdout+child.stderr);
const observed=JSON.parse(readFileSync(own.marker,'utf8'));
if(observed.ledger!==own.memory.NTS_MEMORY_LEDGER||!observed.job)throw Error('nested runner did not start in its private line');
if(lineView(own.memory.NTS_MEMORY_LEDGER).started.length)throw Error('nested runner left its private registration');
if(JSON.stringify(lineView(process.env.NTS_MEMORY_LEDGER).started.map(row=>row.id).sort())!==JSON.stringify(before))throw Error('nested runner registered in the outer line');`;
  // A compiler or census tool records its costs where its environment says:
  // neither a file's own environment nor its fixtures' names the step's records.
  const telemetryControl=`durableRecord(${JSON.stringify(receipt)},[process.env,fixtureEnvironment(t)].map(env=>Object.fromEntries(['NTS_GATE_CASE_COSTS_DIR','NTS_GATE_CHECK_CHANNEL','NTS_GATE_CHECK_CAPABILITY'].map(name=>[name,env[name]??null]))));`;
  for(const [index,path] of paths.entries())writeFileSync(join(root,path),generatedJavaScript(`import{test}from'node:test';import{existsSync,readFileSync,writeFileSync}from'node:fs';import{randomUUID}from'node:crypto';
import{durableRecord}from ${JSON.stringify(join(gate,'durable-record.ts'))};
import{toolingSliceArgs}from ${JSON.stringify(join(gate,'tooling-slice.ts'))};
import{readLimits}from ${JSON.stringify(join(gate,'scopes/memory-limits.ts'))};import{inResidentWorker}from ${JSON.stringify(join(root,'tooling/census/worker-memory.ts'))};
import{hostObservations}from ${JSON.stringify(join(gate,'host-observations.ts'))};import{waitFor}from ${JSON.stringify(join(gate,'test-wait.ts'))};
import{spawnTestUnit,startTestUnit,testUserManager}from ${JSON.stringify(join(gate,'test-unit.ts'))};
import{gateEnvironment}from ${JSON.stringify(join(gate,'canonical-environment.ts'))};import{lineView}from ${JSON.stringify(join(gate,'live-admission.ts'))};
import{fixedMembersUnitCommand}from ${JSON.stringify(join(gate,'test-cgroup-members.ts'))};
import{fixtureEnvironment}from ${JSON.stringify(join(gate,'test-environment.ts'))};
test('file ${index}',async t=>{if(inResidentWorker()||process.env.NTS_CENSUS_POOL_WORKER)throw Error('a tooling entry inherited census worker policy');
if(${index}===0&&!existsSync(${JSON.stringify(join(own,'entered-1'))}))throw Error('the measured costly file was not dispatched first');
const nested=spawnTestUnit(['--scope','--collect','--quiet','--unit=nts-test-file-descendant-'+randomUUID(),...toolingSliceArgs(process.env,'agent'),process.execPath,'--input-type=module','-e',${JSON.stringify(observeCgroup)}]);
const marker='/'+process.env.NTS_TOOLING_SLICE,at=nested.stdout.indexOf(marker+'/');if(nested.status!==0||at<0)throw Error('fixture scope escaped its file: '+nested.stdout+nested.stderr);
const bound=readLimits(nested.stdout.slice(0,at+marker.length)).max;if(!Number.isSafeInteger(bound)||bound<1||bound>6*2**30)throw Error('the file has no finite kernel bound');
const worker=process.env.NTS_TOOLING_SLICE.replace(/-r[a-z0-9]{8}[.]slice$/,'.slice'),aggregate=worker.replace(/-w[a-z0-9]+[.]slice$/,'.slice');
const aggregateMarker='/'+aggregate,aggregateAt=nested.stdout.indexOf(aggregateMarker+'/');
if(aggregateAt<0||readLimits(nested.stdout.slice(0,aggregateAt+aggregateMarker.length)).max!==Infinity)throw Error('the pool retained a static whole-suite cap instead of its step boundary');
const aggregateGroup=nested.stdout.slice(0,aggregateAt+aggregateMarker.length),stepGroup=aggregateGroup.slice(0,aggregateGroup.lastIndexOf('/'));
if(!Number.isSafeInteger(readLimits(stepGroup).max)||readLimits(stepGroup).max<1)throw Error('the aggregate escaped its dynamic step worker bound');
${index===1?nestedControl:telemetryControl}
if(${index}===1){
const live=hostObservations({}),fileGroup=nested.stdout.slice(0,at+marker.length),workerGroup=fileGroup.slice(0,fileGroup.lastIndexOf('/'));
const unit='nts-test-file-charge-'+randomUUID();
const {child,ended,stopped}=startTestUnit(['--scope','--collect','--quiet','--unit='+unit,...toolingSliceArgs(process.env,'agent'),'python3','-c',"import sys; held=bytearray(64*1024**2); print('READY',flush=True); sys.stdin.readline()"],{stdin:'pipe'});
t.after(()=>testUserManager('systemctl',['stop',unit+'.scope']));
let ready=false;child.stdout.on('data',part=>{if(String(part).includes('READY'))ready=true;});
await waitFor('the fixture unit has allocated its memory',()=>ready,{stopped});
// The live allocation belongs to this exact descendant. Other processes in
// the enclosing groups can release memory while the fixture starts.
const fixtureCharge=live.cgroupCharge(fileGroup+'/'+unit+'.scope');
const fileCharge=live.cgroupCharge(fileGroup),workerCharge=live.cgroupCharge(workerGroup);
if(fixtureCharge<32*2**20||fileCharge<fixtureCharge||workerCharge<fixtureCharge)throw Error('fixture memory was not charged inside its file and leased worker: '+JSON.stringify({fixtureCharge,fileCharge,workerCharge}));
child.stdin.end('done');if((await ended).status!==0)throw Error('charge fixture failed');
}
writeFileSync(${JSON.stringify(join(own,'entered-'+index))},nested.stdout);});`));
  const ready=join(own,'ready'),go=join(own,'go'),driver=join(gate,'fixture-driver.mjs');
  writeFileSync(driver,generatedJavaScript(`import{existsSync,watch,writeFileSync}from'node:fs';import{spawn}from'node:child_process';
writeFileSync(${JSON.stringify(ready)},'ready');
await new Promise(resolve=>{const check=()=>{if(existsSync(${JSON.stringify(go)})){watcher.close();resolve();}};const watcher=watch(${JSON.stringify(own)},check);check();});
const child=spawn(process.execPath,[${JSON.stringify(join(gate,'tooling-runner.ts'))},...${JSON.stringify(paths.map(path=>join(root,path)))}],{stdio:'inherit'});
process.exitCode=await new Promise(resolve=>child.once('close',code=>resolve(code??2)));`));
  writeGateFixtureScript(join(gate,'all.sh'),`#!/bin/sh\nif [ "$1" = --list ]; then\ncat <<'NAMES'\n${listed.stdout.trim()}\nNAMES\nelse\nexec node ${JSON.stringify(driver)}\nfi\n`);
  const memoryDir=join(own,'memory'),reading={totalKiB:31*2**20,availableKiB:20*2**20,
    resident:{kind:'fixed' as const,defaultBytes:128*2**20},scopePeak:{kind:'fixed' as const,bytes:128*2**20,resettable:true}};
  const memory=gateFixtureMemory(memoryDir,root,reading);
  declareOwnMembers(memory,[process.pid]);
  // One supplied execution worker makes ordering observable without a host
  // timing assumption or a production parallelism override.
  const observations=JSON.parse(readFileSync(memory.NTS_HOST_OBSERVATIONS,'utf8'));
  observations.width={logical:1,available:1};durableRecord(memory.NTS_HOST_OBSERVATIONS,observations);
  mkdirSync(memory.NTS_GATE_COSTS_DIR,{recursive:true});
  durableRecord(join(memory.NTS_GATE_COSTS_DIR,'tooling-files.json'),Object.fromEntries(paths.map((path,index)=>[path,index+1])));
  assert.equal(writeCostHistory(historyFile(memory),{steps:[{name:'tooling',memory:{unit:'step',peak:16*GiB}}],jobs:[]}),undefined);
  mkdirSync(join(target,'release'),{recursive:true});writeFileSync(join(target,'release/nts'),'#!/bin/sh\nexit 0\n',{mode:0o755});
  const planned=gateEnvironment({...hostEnvironment(process.env),HOME:home},{run,owned:{...memory,CARGO_TARGET_DIR:target}});
  const child=start(t,root,planned.env,join(gate,'run.mjs'),['tooling']);
  await waitFor('the elastic tooling payload to start',()=>existsSync(ready),{stopped:child.stopped});
  writeFileSync(go,'go');
  const code=await child.closed;
  assert.equal(code,0,child.output());
  assert.ok(paths.every((_,index)=>existsSync(join(own,'entered-'+index))),child.output());
  const summary=JSON.parse(readFileSync(join(run,'summary.json'),'utf8')) as {steps:{elastic?:boolean;verdict:string}[];case_costs:{error_count:number;errors:unknown}};
  assert.equal(summary.steps[0]?.elastic,true);assert.equal(summary.steps[0]?.verdict,'PASS');
  const observed=JSON.parse(readFileSync(receipt,'utf8')) as Record<string,string|null>[];
  assert.ok(observed.length===2&&observed.every(row=>Object.values(row).every(value=>value===null)),'both direct and fixture children revoke the enclosing telemetry packet');
  assert.equal(summary.case_costs.error_count,0,JSON.stringify(summary.case_costs.errors));
  assert.equal(existsSync(join(run,'tmp')),false,'a green run leaves no temporary');
  const costs=JSON.parse(readFileSync(join(memory.NTS_GATE_COSTS_DIR,'tooling-files.json'),'utf8')) as Record<string,number>;
  assert.deepEqual(Object.keys(costs).sort(),[...paths].sort());assert.ok(paths.every(path=>costs[path]!>0),'each completed entry published its scheduling cost');
  assert.deepEqual(lineView(memory.NTS_MEMORY_LEDGER),{waiting:[],started:[]},'the runner left its line');
});

// One pool of one worker meets, in order: a cap raised after the controller
// started, two files that must share nothing but that controller, a file past
// its cap, a controller that dies, and a file after both.
test('one leased controller runs each file afresh under its final cap, and loses only the file that ran away or lost it',async t=>{
  const own=testScratch(t,'tooling-file-pool'),root=join(own,'repo'),MiB=2**20,cap=512*MiB;
  copyModuleClosure(['tooling/gate/tooling-file-worker.ts','tooling/gate/test-unit.ts'],root);
  const paths=['first','second','runaway','lost','after'].map(name=>join(own,name+'.test.mjs')),[first,second,runaway,lost,after]=paths as [string,string,string,string,string];
  const started=join(own,'controller-started'),handoff=join(own,'cap-registered');
  const receipt=(path:string,unit:string)=>`durableRecord(${JSON.stringify(path+'.receipt')},{worker:process.env.NTS_TOOLING_SLICE.replace(/-r[a-z0-9]{8}[.]slice$/,'.slice'),child:process.pid,slice:process.env.NTS_TOOLING_SLICE,unit:${unit}});`;
  const entry=(path:string,body:string)=>writeFileSync(path,generatedJavaScript(`import{test}from'node:test';import{existsSync,readFileSync}from'node:fs';import{randomUUID}from'node:crypto';import{spawnSync}from'node:child_process';
import{spawnTestUnit,testUserManager}from ${JSON.stringify(join(root,'tooling/gate/test-unit.ts'))};
import{durableRecord}from ${JSON.stringify(join(root,'tooling/gate/durable-record.ts'))};import{toolingSliceArgs}from ${JSON.stringify(join(root,'tooling/gate/tooling-slice.ts'))};
import{hostObservations}from ${JSON.stringify(join(root,'tooling/gate/host-observations.ts'))};import{readLimits}from ${JSON.stringify(join(root,'tooling/gate/scopes/memory-limits.ts'))};
import{compileSync,memoryRun}from ${JSON.stringify(join(root,'tooling/census/worker-memory.ts'))};
test('entry',t=>{${body}});`));
  entry(first,`if(!existsSync(${JSON.stringify(handoff)}))throw Error('file dispatched before the cap handoff');
if(readLimits(hostObservations({}).ownCgroup()).max!==${cap})throw Error('file cached its startup cap');
globalThis.toolingEntrySeen=true;
const unit='nts-test-file-leftover-'+randomUUID();const child=spawnTestUnit(['--collect','--quiet','--unit='+unit,...toolingSliceArgs(process.env,'agent'),'-p','LimitCORE=0','/usr/bin/sleep','infinity']);if(child.status!==0)throw Error(child.stderr);
const result=compileSync({memoryCapKb:64*1024},'python3',['-c','held=bytearray(128*1024**2); print(len(held))'],{encoding:'utf8'});if(!result.memoryKilled)throw Error('the helper skipped its private budget');t.after(async()=>{const run=memoryRun();run.close();await run.closed;});
${receipt(first,'unit')}`);
  entry(second,`if(globalThis.toolingEntrySeen)throw Error('reused test process');
const previous=JSON.parse(readFileSync(${JSON.stringify(first+'.receipt')},'utf8'));if(testUserManager('systemctl',['is-active',previous.unit]).stdout.trim()==='active')throw Error('preceding file did not drain its fixture service');
${receipt(second,"''")}`);
  entry(runaway,`const r=spawnSync('python3',['-c','held=bytearray(${cap+128*MiB}); print(len(held))']);if(r.status!==0)throw Error('runaway child stopped');`);
  entry(lost,'');entry(after,'');
  // The controller says when it has read its startup allowance, and dies as
  // it takes the lost file; the module is otherwise the product's own.
  const worker=join(root,'tooling/gate/tooling-file-worker.ts');
  const bootstrap='const bootstrapMemoryMax=readLimits(process.env.NTS_CENSUS_WORKER_GROUP!).max;',dispatch="    const directory=mkdtempSync(join(dirname(request.complete),'file-'))";
  let source=readFileSync(worker,'utf8');
  for(const [anchor,with_] of [[bootstrap,bootstrap+`\n(await import('node:fs')).writeFileSync(${JSON.stringify(started)},'ready');`],[dispatch,`    if(path===${JSON.stringify(lost)})process.exit(19);\n`+dispatch]] as const){
    assert.equal(source.split(anchor).length,2,'the controller still has its one '+anchor);source=source.replace(anchor,()=>with_);
  }
  writeFileSync(worker,source);
  const helper=join(own,'pool.mjs'),result=join(own,'result.json'),here=(path:string)=>JSON.stringify(new URL(path,import.meta.url).href);
  writeFileSync(helper,generatedJavaScript(`import{existsSync,writeFileSync}from'node:fs';import{testUserManager}from ${here('./test-unit.ts')};import{durableRecord}from ${here('./durable-record.ts')};
import{MemoryRun}from ${here('../census/worker-memory.ts')};import{runMemoryWorkers}from ${here('../census/worker-pool.ts')};import{runAsCommand}from ${here('../differential/command-entry/main.ts')};
runAsCommand(import.meta.url,async()=>{const memory=new MemoryRun({budgetBytes:${2*cap}}),make=memory.worker.bind(memory),property=(unit,bytes)=>{const r=testUserManager('systemctl',['set-property','--runtime',unit,'MemoryMax='+bytes]);if(r.status!==0)throw Error(r.stderr);};
let raised=false;
memory.worker=(...args)=>{const worker=make(...args);if(raised)return worker;const ready=worker.ready.bind(worker);property(worker.slice,${cap/2});
worker.ready=scope=>{
  if(!ready(scope)||!existsSync(${JSON.stringify(started)}))return false;
  if(!raised){property(worker.slice,${cap});property(scope.unit,${cap});writeFileSync(${JSON.stringify(handoff)},'ready');raised=true;}
  return true;
};return worker;};
const rows=[];let incident='';
try{await runMemoryWorkers({paths:${JSON.stringify(paths)},jobs:1,memory,workerBytes:${cap},token:async()=>()=>{},args:()=>[${JSON.stringify(worker)},JSON.stringify({files:${JSON.stringify(paths)},complete:${JSON.stringify(join(own,'complete.json'))},nonce:'pool'})],onRow:row=>rows.push(row)});}catch(error){incident=String(error);}
durableRecord(${JSON.stringify(result)},{incident,rows:rows.map(row=>({path:row.path,bucket:row.bucket,status:row.result?.status}))});});`));
  const planned=gateEnvironment(fixtureEnvironment(t),{run:join(own,'environment'),owned:ownMemory(join(own,'memory'),{clock:{kind:'fixed',now:0}})});
  const child=start(t,own,planned.env,helper);
  assert.equal(await child.closed,0,child.output());
  const seen=JSON.parse(readFileSync(result,'utf8')) as {incident:string;rows:{path:string;bucket:string;status?:number}[]},why=JSON.stringify(seen)+child.output();
  assert.deepEqual(seen.rows.map(row=>row.path),[first,second,runaway,after],why);
  for(const row of seen.rows)if(row.path!==runaway)assert.deepEqual([row.bucket,row.status],['tooling',0],why);
  assert.ok(seen.rows[2]!.bucket==='memory-cap'||seen.incident.includes('exceeded its own'),why);
  assert.ok(seen.incident.includes('lost '+lost),why);
  const [a,b]=[first,second].map(path=>JSON.parse(readFileSync(path+'.receipt','utf8')) as {worker:string;child:number;slice:string});
  assert.equal(a!.worker,b!.worker);assert.notEqual(a!.child,b!.child);assert.notEqual(a!.slice,b!.slice);
  assert.match(child.output(),new RegExp(`"bootstrapBoundBytes":${cap/2},"fileBoundBytes":${cap}`));
});
