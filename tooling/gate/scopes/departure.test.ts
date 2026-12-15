import { startTestUnit, testUserManager } from "../test-unit.ts";
import {fixedMembersUnitCommand} from '../test-cgroup-members.ts';
import {gateFixtureMemory,writeGateFixtureScript} from '../fixed-members-fixture.ts';
import assert from 'node:assert/strict';
import {test} from 'node:test';
import {randomUUID} from 'node:crypto';
import {createWriteStream,existsSync,readFileSync,readdirSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {fileURLToPath} from 'node:url';
import {createInterface} from 'node:readline';
import {gateCpus} from '../affinity.ts';
import {gateEnvironment} from '../canonical-environment.ts';
import {contentCacheEnvironment,FIXTURE_ENVIRONMENT} from '../cache-environment.ts';
import {hostEnvironment} from '../host-environment.ts';
import {ENVIRONMENT_CONTEXT} from '../../differential/oracle-seal/main.ts';
import {systemdEnvironment} from '../environment.ts';
import {copyModuleClosure} from '../module-closure-fixture.ts';
import {CPU_WEIGHT,OOM_SCORE,RANK_SLICES} from '../ranks.ts';
import {fixtureEnvironment} from '../test-environment.ts';
import {testScratch} from '../test-scratch.ts';
import {spawnTest,waitFor} from '../test-wait.ts';
import {generatedJavaScript} from '../generated-javascript.ts';
import {hostObservations} from '../host-observations.ts';
import {withoutHanded} from '../test-memory.ts';
import {ownUnit} from './bound-slice.ts';
import {cgroupIdentity} from './step-scope.ts';
import {treeRunLockPath} from '../tree-run-lock.ts';
import {USER_MANAGER_PROBE_MS} from '../user-manager.ts';

type Summary={verdict:string;interrupted:string|null;scope_cleanup:{state:string;reason?:string};
  diagnostics:{state:string;workersPressure:{observedAt:string;departedAt:string|null}};
  steps:{verdict:string;instrument?:{kind:string}}[]};

function startDepartureUnit(name:string,command:string[],options:{cwd:string;env:NodeJS.ProcessEnv;stdin?:'pipe'}){
  const unit=`nts-test-${name}-${randomUUID()}.service`;
  const parent=ownUnit();assert.ok(parent);
  const args=[
    `--unit=${unit}`,'--collect','--quiet','--wait','--pipe',`--slice=${RANK_SLICES.agent}`,
    '--property=LimitCORE=0','--property=KillMode=control-group',`--property=PartOf=${parent}`,
    `--property=CPUWeight=${CPU_WEIGHT.agent}`,`--property=OOMScoreAdjust=${OOM_SCORE.agent}`,
    `--property=CPUAffinity=${gateCpus('0-31').replaceAll(',',' ')}`,
    `--working-directory=${options.cwd}`,...systemdEnvironment(options.env),'--',...command,
  ];
  return {unit,...startTestUnit(args,options)};
}

function stage(source:string,at:string,replacement:string):string{
  assert.equal(source.split(at).length,2,`expected one fixture entry at ${at}`);
  return source.replace(at,replacement);
}

function departureRecords(directory:string):string{return generatedJavaScript(`
import {existsSync as departureExists,watch as departureWatch} from 'node:fs';
import {durableRecord as writeDepartureRecord} from './durable-record.ts';
const departurePath=name=>${JSON.stringify(directory)}+'/'+name;
const departureRecord=(name,value={})=>writeDepartureRecord(departurePath(name),value);
const departureHas=name=>departureExists(departurePath(name));
const departureWait=name=>new Promise(resolve=>{
 const ready=()=>{if(departureHas(name)){watcher.close();resolve();}};
 const watcher=departureWatch(${JSON.stringify(directory)},ready);ready();
});
`);}

for(const arm of ['normal','standalone','cancel','admitted','unanswered'] as const)test(
  arm==='standalone'?'a standalone gate publishes its exact root slice and owner before the first step':
  arm==='unanswered'?'a withheld fence during step exit leaves kernel cleanup to the named owner and joins the report':
  `an acquired runner root ${arm==='normal'?'closes green':'departs before named cancellation cleanup without becoming green'}${arm==='admitted'?' through agent admission':''}`,async t=>{
  const own=testScratch(t,'runner-root-departure-'+arm),repo=join(own,'repo'),run=join(own,'run'),env=fixtureEnvironment(t);
  copyModuleClosure(['tooling/gate/run.mjs','tooling/gate/durable-record.ts'],repo);
  const entry=join(repo,'tooling/gate/run.mjs'),worker=join(repo,'tooling/gate/user-manager-peer-worker.ts');
  const peer=join(repo,'tooling/gate/user-manager.ts');
  const stoppedStep=join(repo,'tooling/gate/departure-step.mjs');
  const records=departureRecords(own);
  const activeStep=arm==='unanswered',standalone=arm==='standalone',finishes=arm==='normal'||standalone;
  const startup='if (!setupFailure) {\n  try {\n    registerRun();';
  const cancel='    tok.cancel();\n    stop(why);';
  let source=stage(readFileSync(entry,'utf8'),'#!/usr/bin/env node\n',records);
  source=stage(source,startup,generatedJavaScript(`
if(!setupFailure&&scopes){
 departureRecord('ready.json',{slice:scopes.slice,group:scopes.group,pressure:diagnostics.report().workersPressure,
   inheritedContext:process.env[${JSON.stringify(ENVIRONMENT_CONTEXT)}]!==undefined});
 ${activeStep?'':'await departureWait("leave-startup");'}
}
`)+startup);
  source=stage(source,cancel,generatedJavaScript(`
if(reason.kind==='signal')departureRecord('cancellation.json',{replyPublished:departureHas('reply-published')});
`)+cancel+generatedJavaScript(`
if(reason.kind==='signal')departureRecord('leave-startup');
`));
  if(activeStep){
    const completion='    const relinquished=()=>{';
    source=stage(source,completion,generatedJavaScript(`
departureRecord('step-completion');
await departureWait('release-completion');
`)+completion);
    const scopeFile=join(repo,'tooling/gate/scopes/step-scope.ts'),drain='  async drain(): Promise<ScopeDrain> {';
    writeFileSync(scopeFile,stage(readFileSync(scopeFile,'utf8'),drain,`${drain}
    if((await import('node:fs')).existsSync(${JSON.stringify(join(own,'fail-fence'))}))
      (await import('node:fs')).writeFileSync(${JSON.stringify(join(own,'unexpected-drain'))},'unexpected drain');`));
    writeFileSync(stoppedStep,records+generatedJavaScript(`
const keep=departureWatch(${JSON.stringify(own)},()=>{});
process.once('SIGTERM',()=>keep.close());
departureRecord('step-ready');
`));
  }
  writeFileSync(entry,source);
  const wait="    // The caller's deadline holds even while the worker is receiving messages.";
  writeFileSync(peer,records+stage(readFileSync(peer,'utf8'),wait,generatedJavaScript(`
if(operation.kind==='ping')departureRecord('reply-waiting');
`)+wait));
  const reply='  let bytes=Buffer.from(JSON.stringify(reply));';
  writeFileSync(worker,records+stage(readFileSync(worker,'utf8'),reply,generatedJavaScript(`
if(operation.kind==='ping'){
 departureRecord('reply-held',{reply});
 await departureWait('release-reply');
 if(departureHas('fail-fence'))return;
 departureRecord('reply-published');
}
`)+reply));
  const listed=spawnTest('sh',[fileURLToPath(new URL('../all.sh',import.meta.url)),'--list'],{cwd:repo,env,encoding:'utf8'});
  assert.equal(listed.status,0,listed.stderr);
  writeGateFixtureScript(join(repo,'tooling/gate/all.sh'),`#!/bin/sh
if [ "$1" = --list ]; then
cat <<'NAMES'
${listed.stdout.trim()}
NAMES
else ${activeStep?`exec "${process.execPath}" "${stoppedStep}"`:'exit 0'}; fi
`);
  const owned={...gateFixtureMemory(join(own,'observations'),repo,{pressure:{kind:'live'}}),
    NTS_GATE_STEPS:'old-paths',NTS_GATE_SLOTS:'1',CARGO_TARGET_DIR:join(own,'target')};
  // Give the standalone runner a private observation packet while letting
  // run.mjs create its canonical context locally after process startup.
  const runnerEnv=standalone
    ?{...hostEnvironment(env),...contentCacheEnvironment(env),[FIXTURE_ENVIRONMENT]:'1',...owned,NTS_GATE_RUN_DIR:run}
    :gateEnvironment(withoutHanded(env),{run,owned}).env;
  const receiptFile=()=>{
    if(!existsSync(run))return undefined;
    const receipts=readdirSync(run).filter(name=>/^temporary-owner-.*\.json$/.test(name));
    assert.ok(receipts.length<=1,'each fixture runner owns at most one temporary');
    return receipts[0]?join(run,receipts[0]):undefined;
  };
  const runner=fixedMembersUnitCommand([process.execPath,entry]);
  const payload=arm==='admitted'
    ?[process.execPath,fileURLToPath(new URL('../admit.ts',import.meta.url)),'--key','tooling-tests','--',...runner]
    :runner;
  const instrument=join(own,'runner-instrument.json');
  const command=['/usr/bin/env',...(standalone?['--unset='+ENVIRONMENT_CONTEXT]:[]),...Object.entries(runnerEnv).filter(([,value])=>value!==undefined).map(([name,value])=>name+'='+value),
    ...(activeStep?[`NTS_GATE_STEP_RESULT=${instrument}`,'NTS_GATE_STEP=gate-child',`NTS_GATE_STEP_ATTEMPT=${run}`]:[]),...payload];
  const output=createWriteStream(join(own,'runner.log'));
  const {unit,child,ended,stopped}=startDepartureUnit('root-departure',command,{cwd:repo,env});
  child.stdout.pipe(output,{end:false});child.stderr.pipe(output,{end:false});
  let result:{code:number|null;signal:NodeJS.Signals|null}|undefined;
  const closed=new Promise<NonNullable<typeof result>>((done,reject)=>{
    output.once('error',reject);
    void ended.then(({status,signal})=>output.end(()=>{result={code:status,signal};done(result);}),
      error=>output.end(()=>reject(error)));
  });
  void closed.catch(()=>{});
  const stop=()=>{const answer=testUserManager('systemctl', ['stop','--no-block',unit], { env });assert.equal(answer.status,0,answer.stderr);};
  const has=(name:string)=>existsSync(join(own,name));
  const put=(name:string)=>writeFileSync(join(own,name),'');
  const read=(name:string)=>JSON.parse(readFileSync(join(own,name),'utf8'));
  const summaryPath=join(run,'summary.json'),lock=treeRunLockPath(repo);
  try{
  await waitFor('the actual runner to acquire its worker endpoint before any step',()=>has('ready.json'),{stopped});
  const placement=testUserManager('systemctl',['show','--property=Slice,CPUWeight,OOMScoreAdjust,KillMode',unit],{env});
  assert.equal(placement.status,0,placement.stderr);
  assert.deepEqual(placement.stdout.trim().split('\n').sort(),[
    `CPUWeight=${CPU_WEIGHT.agent}`,'KillMode=control-group',`OOMScoreAdjust=${OOM_SCORE.agent}`,`Slice=${RANK_SLICES.agent}`,
  ]);
  const ready=read('ready.json') as {slice:string;group:string;pressure:{departedAt:string|null};inheritedContext:boolean};
  assert.ok(ready.pressure);assert.equal(ready.pressure.departedAt,null);
  if(standalone){
    assert.equal(ready.inheritedContext,false);
    const file=receiptFile();assert.ok(file,'run temporary receipt exists before the gate starts its first step');
    const receipt=JSON.parse(readFileSync(file,'utf8'));
    assert.equal(receipt.unit,unit);
    assert.deepEqual(receipt.bindings?.find((binding:{unit:string})=>binding.unit===ready.slice),
      {unit:ready.slice,boundTo:unit},'the exact gate root and launcher are in the receipt before first step entry');
  }
  if(finishes)put('leave-startup');
  else{
    if(activeStep)await waitFor('the real step to enter its scope',()=>has('step-ready'),{stopped});
    stop();
    await waitFor('the caller to wait while the peer withholds its reply',()=>
      has('reply-waiting')&&has('reply-held')||has('cancellation.json'),{stopped});
    assert.equal(has('cancellation.json'),false,'cancellation began before the manager reply was delivered');
    assert.deepEqual((read('reply-held') as {reply:unknown}).reply,{},'the withheld peer result is a real successful Ping');
    await waitFor('the acquired worker root to depart with the reply still withheld',()=>cgroupIdentity(ready.group)===undefined,{stopped});
    assert.equal(has('cancellation.json'),false,'the worker root departed before cancellation');
    assert.equal(existsSync(summaryPath),false);
    if(activeStep)put('fail-fence');
    put('release-reply');
    if(activeStep){
      await waitFor('the exited real step to enter local completion',()=>has('step-completion'),{stopped});
      assert.equal(existsSync(lock),true,'the step completion still owns the tree lock');
      assert.equal(existsSync(summaryPath),false,'the step completion still owns its report');
      assert.equal(existsSync(instrument),false,'the typed receipt waits for local owners');
      put('release-completion');
    }
  }
  const exit=await closed,summary=JSON.parse(readFileSync(summaryPath,'utf8')) as Summary;
  assert.equal(existsSync(lock),false);
  assert.equal(summary.scope_cleanup.state,activeStep?'error':'complete',summary.scope_cleanup.reason??'gate reported incomplete scope cleanup');
  assert.equal(summary.diagnostics.state,activeStep?'incomplete':'complete');
  const finalDiagnostic=JSON.parse(readFileSync(join(run,'diagnostics.jsonl'),'utf8').trimEnd().split('\n').at(-1)!) as {kind:string};
  assert.equal(finalDiagnostic.kind,'run-diagnostics-complete','the terminal diagnostics record precedes the report');
  if(finishes){
    assert.equal(exit.code,0);assert.equal(summary.verdict,'green');assert.equal(summary.interrupted,null);
    assert.equal(summary.diagnostics.workersPressure.departedAt,null);
  }else{
    assert.equal(exit.code,143);assert.equal(summary.interrupted,'signal SIGTERM');
    assert.notEqual(summary.verdict,'green');assert.ok(summary.steps.every(step=>step.verdict!=='PASS'));
    if(activeStep){
      assert.ok(summary.scope_cleanup.reason?.includes(`no reply within ${USER_MANAGER_PROBE_MS} ms`));
      assert.equal(has('unexpected-drain'),false);
      assert.equal(has('cancellation.json'),false);
      assert.equal(summary.steps[0]?.instrument?.kind,'user-manager');
      const fault=read('runner-instrument.json') as {kind:string;step:string;reason:string};
      assert.equal(fault.kind,'user-manager');assert.equal(fault.step,'gate-child');
      assert.ok(fault.reason.includes(`no reply within ${USER_MANAGER_PROBE_MS} ms`));
    }else{
      assert.deepEqual(read('cancellation.json'),{replyPublished:true});
      assert.ok(summary.diagnostics.workersPressure.departedAt);
      assert.ok(summary.diagnostics.workersPressure.observedAt<=summary.diagnostics.workersPressure.departedAt);
    }
  }
  t.diagnostic(JSON.stringify({arm,exit,verdict:summary.verdict,interrupted:summary.interrupted,cleanup:summary.scope_cleanup,
    diagnostics:summary.diagnostics.state,workersPressure:summary.diagnostics.workersPressure}));
  }finally{
    // Drain before testScratch/fixtureEnvironment's teardown hooks can remove
    // files still used by the runner or its temporary backstop's ExecStopPost.
    put('release-reply');put('release-completion');put('leave-startup');
    try{if(!result)stop();}finally{
      try{await closed;}finally{
        const receipt=receiptFile();
        if(receipt){
          const {backstop}=JSON.parse(readFileSync(receipt,'utf8')) as {backstop:string};
          await waitFor('the run temporary backstop to finish',()=>{
            const state=testUserManager('systemctl',['show',backstop,'--property=ActiveState','--value'],{env});
            assert.equal(state.status,0,state.stderr);
            return /^(inactive|failed)\s*$/.test(state.stdout);
          });
        }
      }
    }
  }
});

test('departure readiness and reply records stay private until payload output completes',async t=>{
 const own=testScratch(t,'departure-record-publication'),repo=join(own,'repo'),env=fixtureEnvironment(t);
 const observations=hostObservations(env);
 copyModuleClosure(['tooling/gate/durable-record.ts'],repo);
 const entry=join(repo,'tooling/gate/departure-publication.mjs');
 writeFileSync(entry,generatedJavaScript(`import * as fs from 'node:fs';
import {mock} from 'node:test';
let opened=0;
const put=(target,bytes,options)=>{
 const borrowed=typeof target==='number',fd=borrowed?target:fs.openSync(target,'w');
 try{
  process.stdout.write(JSON.stringify({opened:++opened})+'\\n');
  fs.readSync(0,Buffer.alloc(1),0,1,null);
  fs.writeFileSync(fd,bytes,options);
 }finally{if(!borrowed)fs.closeSync(fd);}
};
const facade={...fs.default,writeFileSync:put},exports={...fs,default:facade,writeFileSync:put};
if('module.exports' in exports)exports['module.exports']=facade;
mock.module('node:fs',{exports});
await import('./departure-records.mjs');
`));
 writeFileSync(join(repo,'tooling/gate/departure-records.mjs'),departureRecords(own)+generatedJavaScript(`
await new Promise(resolve=>{
 const keep=departureWatch(${JSON.stringify(own)},()=>{});
 process.once('SIGTERM',()=>{departureRecord('reply-held',{reply:{}});keep.close();resolve();});
 departureRecord('ready.json',{group:'owned-group',pressure:{departedAt:null}});
});
`));
 const {unit,child,ended,stopped}=startDepartureUnit('departure-publication',
   [process.execPath,'--experimental-test-module-mocks',entry],{cwd:repo,env,stdin:'pipe'});
 const opened:number[]=[];
 createInterface({input:child.stdout}).on('line',line=>{opened.push((JSON.parse(line) as {opened:number}).opened);});
 const ctl=(verb:string)=>{const result=testUserManager('systemctl', [verb,...(verb==='kill'?['--signal=SIGTERM']:[]),unit], { env });assert.equal(result.status,0,result.stderr);};
 try{
  for(const [index,name]of ['ready.json','reply-held'].entries()){
   await waitFor('departure publisher opened '+name,()=>opened.length>index,{stopped});
   assert.equal(opened[index],index+1);const target=join(own,name);
   assert.equal(existsSync(target),false,'the final departure record is absent while its payload is incomplete');
   const pending=readdirSync(own).filter(file=>file.startsWith(name+'.'));assert.equal(pending.length,1);
   assert.equal(readFileSync(join(own,pending[0]!)).length,0,'the producer is paused before any payload byte');
   child.stdin!.write('x');
   await waitFor('complete departure publication '+name,()=>existsSync(target),{stopped});
   const value=JSON.parse(readFileSync(target,'utf8'));
   assert.deepEqual(value,index===0?{group:'owned-group',pressure:{departedAt:null}}:{reply:{}});
   if(index===0)ctl('kill');
  }
  const result=await ended;assert.deepEqual([result.status,result.signal],[0,null],result.stderr);
  assert.deepEqual(readdirSync(own).filter(file=>/^(ready\.json|reply-held)\./.test(file)),[]);
 }finally{
  const teardownStarted=observations.now();
  if(child.exitCode===null&&child.signalCode===null){
   // Deliver EOF to the paused publisher before a synchronous unit-stop wait.
   await new Promise<void>(resolve=>child.stdin!.end(resolve));
   if(child.exitCode===null&&child.signalCode===null)ctl('stop');
  }
  const result=await ended;
  t.diagnostic(JSON.stringify({publicationTeardownMs:observations.now()-teardownStarted,child:{code:result.status,signal:result.signal}}));
 }
});
