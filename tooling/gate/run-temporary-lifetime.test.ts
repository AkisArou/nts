import { accountingHolder, testUserManager, spawnTestUnit, startTestUnit } from "./test-unit.ts";
import assert from 'node:assert/strict';
import {test,type TestContext} from 'node:test';
import {randomUUID} from 'node:crypto';
import {chmodSync,closeSync,constants,existsSync,lstatSync,mkdirSync,openSync,readFileSync,renameSync,rmSync,symlinkSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {fileURLToPath} from 'node:url';
import {captureRunTemporary,createRunOracleImage,discardRunTemporary} from './run-temporary.ts';
import {adoptPreparedRunTemporary,backstopSliceProperties,closeRunTemporary,ownRunTemporary} from './run-temporary-lifetime.ts';
import {requirePlacement,requireOwnUnit,startBoundSlice} from './scopes/bound-slice.ts';
import {newToolingSlice,stopToolingSlice} from './tooling-slice.ts';
import {ownedSliceTeardown,registerOwnedTeardown} from './owned-slice-teardown-fixture.ts';
import type {SpawnSyncReturns} from 'node:child_process';
import {gateEnvironment} from './canonical-environment.ts';
import {hostEnvironment} from './host-environment.ts';
import {contentCacheEnvironment,FIXTURE_ENVIRONMENT} from './cache-environment.ts';
import {copyModuleClosure} from './module-closure-fixture.ts';
import {gateFixtureMemory,writeGateFixtureScript} from './fixed-members-fixture.ts';
import {treeProcessFixture} from '../landing/tree-users-fixture.ts';
import {hostObservations} from './host-observations.ts';
import {ownMemory} from './test-memory.ts';
import {fixtureEnvironment} from './test-environment.ts';
import {systemdEnvironment} from './environment.ts';
import {durableRecord} from './durable-record.ts';
import {infrastructureProbe} from './infrastructure-probe.ts';
import {newTestScratch,testScratch} from './test-scratch.ts';
import {spawnTest,waitFor} from './test-wait.ts';
import {buildNonDumpable} from './non-dumpable-fixture.ts';
import {processCgroup} from '../landing/tree-users.ts';
import {spawn,type ChildProcess} from 'node:child_process';
import {UserBusUnreachableError} from './user-manager.ts';
import {once} from 'node:events';

function fixture(t:Parameters<typeof testScratch>[0]){
  const home=testScratch(t,'temporary-lifetime'),run=join(home,'.cache/runs/test');
  const temporary=captureRunTemporary(run,undefined,home),s=lstatSync(run),token=temporary.creation!.token,file=join(run,'temporary-owner-'+token+'.json');
  const r={version:1,token,run,temporary,parent:{path:run,dev:s.dev,ino:s.ino,uid:s.uid},owner:'00000000-0000-0000-0000-000000000000 1 1',unit:'fixture.service',invocation:'a'.repeat(32),backstop:`nts-tmp${token.replaceAll('-','')}.service`};
  writeFileSync(join(temporary.path,'.nts-run-token'),token);durableRecord(file,r);
  const env=fixtureEnvironment(t,ownMemory(join(home,'observations'),{allocated:{kind:'fixed',defaultBytes:8192}})),host=hostObservations(env),log:string[]=[];
  const close=(green=false,options:Parameters<typeof closeRunTemporary>[5]={})=>closeRunTemporary(file,token,home,green,host,{log:line=>log.push(line),...options});
  return {home,run,temporary,token,file,r,env,host,log,close};
}
test('explicit adoption binds the whole prepared root by identity regardless of its contents',t=>{
  for(const setup of [false,true]){
    const home=testScratch(t,'prepared-temporary'),run=join(home,'.cache/run'),path=join(run,'tmp');
    mkdirSync(path,{recursive:true});if(setup){
      mkdirSync(join(path,'oracle-resolution'));writeFileSync(join(path,'oracle-resolution/setup'),'resolved');
      writeFileSync(join(path,'compiler-scratch'),'compiler');symlinkSync(home,join(path,'setup-alias'));
    }
    const prior=captureRunTemporary(run,undefined,home);assert.equal(prior.creation,undefined);
    const adopted=adoptPreparedRunTemporary(prior,run,home),parent=lstatSync(run);
    assert.equal(adopted.dev,prior.dev);assert.equal(adopted.ino,prior.ino);
    assert.equal(adopted.creation!.parentDev,parent.dev);assert.equal(adopted.creation!.parentIno,parent.ino);
    assert.match(adopted.creation!.token,/^[a-f0-9-]{36}$/);
    if(setup)assert.equal(readFileSync(join(path,'compiler-scratch'),'utf8'),'compiler');
  }
});
test('prepared adoption refuses root aliases, foreign uid identities, wrong parents and existing receipts by name',t=>{
  for(const change of ['alias','foreign-uid','wrong-parent','wrong-run','replaced','receipt'] as const){
    const home=testScratch(t,'invalid-prepared-temporary'),run=join(home,'.cache/run'),path=join(run,'tmp');
    mkdirSync(path,{recursive:true});const prior=captureRunTemporary(run,undefined,home);
    const receipt=join(run,'temporary-owner-'+randomUUID()+'.json');
    if(change==='alias'||change==='replaced'){renameSync(path,path+'-original');if(change==='alias')symlinkSync(path+'-original',path);else mkdirSync(path);}
    if(change==='receipt')writeFileSync(receipt,'existing authority');
    const handed=change==='foreign-uid'?{...prior,uid:prior.uid+1}:change==='wrong-parent'?{...prior,parent:home}:prior;
    const expected={
      alias:'run temporary directory was replaced: '+path,
      'foreign-uid':'run temporary directory was replaced: '+path,
      'wrong-parent':'run temporary directory was replaced: '+path,
      'wrong-run':'prepared run temporary path differs from its run: '+path,
      replaced:'run temporary directory was replaced: '+path,
      receipt:'prepared run temporary already has a lifetime receipt: '+receipt,
    }[change];
    assert.throws(()=>adoptPreparedRunTemporary(handed,change==='wrong-run'?run+'-other':run,home),{message:expected});
    assert.equal(existsSync(path),true);
    if(change==='receipt')assert.equal(readFileSync(receipt,'utf8'),'existing authority');
  }
});
test('a candidate runner adopts the current service prepared tmp, runs a step and closes its lifetime',t=>{
  const scope=testScratch(t,'queued-temporary'),base=fixtureEnvironment(t);
  const caches={...contentCacheEnvironment(base),[FIXTURE_ENVIRONMENT]:base[FIXTURE_ENVIRONMENT]};
  // Always exercise a nested test harness, including in the focused route.
  // The old service's launcher carries host tools and owned grants, without
  // inheriting the harness's run, dependency image or execution policy.
  const parent=gateEnvironment({...base,HOME:scope},{run:join(scope,'.cache/harness'),owned:{...caches,...ownMemory(join(scope,'harness-observations'))}});
  const home=join(parent.temporary.path,'creator'),root=join(home,'repo'),gate=join(root,'tooling/gate'),run=join(home,'.cache/runs/queued');
  mkdirSync(home,{recursive:true});
  copyModuleClosure(['tooling/gate/run.mjs'],root);
  const source=fileURLToPath(new URL('./',import.meta.url));
  const listed=spawnTest('sh',[join(source,'all.sh'),'--list'],{encoding:'utf8'});assert.equal(listed.status,0,listed.stderr);
  writeGateFixtureScript(join(gate,'all.sh'),`#!/bin/sh\nif [ "$1" = --list ]; then\ncat <<'NAMES'\n${listed.stdout.trim()}\nNAMES\nelse\n  printf ran > "$NTS_GATE_RUN_DIR/step-ran"\n  printf '%s' "$NTS_GATE_ENV_CONTEXT" > "$NTS_GATE_RUN_DIR/observed-context.json"\nfi\n`);
  // Main's pre-lifetime creator makes tmp before candidate environment setup.
  // Keep that actual on-disk preparation: no creation record or lifetime token.
  mkdirSync(join(run,'tmp'),{recursive:true});
  mkdirSync(join(run,'tmp/oracle-resolution'),{mode:0o700});writeFileSync(join(run,'tmp/oracle-resolution/setup'),'setup');
  writeFileSync(join(run,'tmp/compiler-scratch'),'compiler');
  const sentinel=join(home,'outside-sentinel');writeFileSync(sentinel,'keep');symlinkSync(sentinel,join(run,'tmp/setup-alias'));
  const launcher:NodeJS.ProcessEnv={...hostEnvironment(parent.env),...caches,HOME:home};
  assert.equal(launcher.NTS_GATE_ENV_CONTEXT,undefined);
  const planned=gateEnvironment(launcher,{run,owned:{...caches,NTS_GATE_STEPS:'rustfmt',CARGO_TARGET_DIR:join(root,'target'),...gateFixtureMemory(join(home,'observations'),root)}});
  assert.equal(planned.temporary.creation,undefined);
  assert.deepEqual(Object.keys(JSON.parse(planned.env.NTS_GATE_ENV_CONTEXT!).temporary).sort(),['dev','ino','parent','path','uid']);
  durableRecord(join(home,'environment.json'),planned.env);
  const unit=`nts-841-prepared-${randomUUID()}.service`;
  t.after(()=>{testUserManager('systemctl', ['stop',unit]);});
  const actual=spawnTestUnit(['--collect','--wait','--pipe',`--unit=${unit}`,'-p','CPUWeight=20','-p','LimitCORE=0',...systemdEnvironment(),
    'taskset','-c','0-3,6-31',process.execPath,fileURLToPath(new URL('./run-temporary-lifetime-fixture.ts',import.meta.url)),home,'prepared-runner',join(home,'unused-ready')]);
  assert.equal(actual.status,0,actual.stdout+actual.stderr);assert.equal(readFileSync(join(run,'step-ran'),'utf8'),'ran');
  const summary=JSON.parse(readFileSync(join(run,'summary.json'),'utf8'));
  assert.equal(summary.verdict,'green');assert.equal(summary.steps[0].verdict,'PASS');assert.equal(summary.temporary.state,'removed after green');
  assert.equal(existsSync(join(run,'tmp')),false);assert.match(readFileSync(join(run,'temporary.log'),'utf8'),/adopted pre-lifetime launcher temporary/);
  assert.equal(readFileSync(sentinel,'utf8'),'keep','disposal never follows an adopted entry link');
  const observed=JSON.parse(readFileSync(join(run,'observed-context.json'),'utf8'));
  assert.ok(observed.temporary.creation,'steps receive the adopted lifetime authority');
  const receipt=JSON.parse(readFileSync(join(run,'temporary-owner-'+observed.temporary.creation.token+'.json'),'utf8'));
  assert.ok(receipt.closed);assert.deepEqual(receipt.temporary.creation,observed.temporary.creation);
});
test('a drained green removes tmp and logs run id and allocated bytes once',t=>{
  const f=fixture(t);writeFileSync(join(f.temporary.path,'input.ts'),'input');
  const result=f.close(true);assert.equal(result.state,'removed after green');assert.equal(result.bytes,8192);assert.equal(existsSync(f.temporary.path),false);
  assert.deepEqual(f.close(true),result);assert.equal(f.log.filter(line=>line.startsWith('gate tmp: removed ')).length,1);
  assert.match(f.log.at(-1)!,new RegExp('run='+f.run+' .*bytes='+result.bytes));
});
for(const green of [true,false])test(`mode-000 diagnostics cannot block ${green?'green':'red'} disposal`,t=>{
  const f=fixture(t),directory=join(f.temporary.path,'unreadable'),file=join(f.temporary.path,'stderr.txt');
  mkdirSync(directory);writeFileSync(join(directory,'input.ts'),'inaccessible');chmodSync(directory,0);
  writeFileSync(file,'inaccessible stderr');chmodSync(file,0);
  let measured=false;
  const host={...f.host,allocatedBytes:(path:string)=>{
    assert.equal(path,f.temporary.path);assert.equal(lstatSync(directory).mode&0o700,0o700,'normalize before measuring');
    measured=true;return f.host.allocatedBytes(path);
  }};
  const result=closeRunTemporary(f.file,f.token,f.home,green,host,{log:line=>f.log.push(line)});
  assert.equal(measured,true);assert.equal(result.bytes,8192);assert.equal(existsSync(f.temporary.path),false);
  if(!green){
    const manifest=JSON.parse(readFileSync(join(result.diagnostics!.path,'manifest.json'),'utf8'));
    assert.equal(manifest.skipped.length,2);assert.ok(f.log.some(line=>line.includes('diagnostic skipped:')&&line.includes('EACCES')));
  }
});
test('a red step reference resolves after close ahead of unreferenced scratch at the file cap',t=>{
  const f=fixture(t),filler=join(f.temporary.path,'conformance262'),artifact=join(f.temporary.path,'nts-blockers owned');
  mkdirSync(filler);for(let i=0;i<4096;i++)writeFileSync(join(filler,String(i)),'scratch');
  mkdirSync(artifact);writeFileSync(join(artifact,'child.stderr'),'failing child');
  writeFileSync(join(f.run,'blockers.log'),'padding'.repeat(9361)+`\n  kept ${artifact}\n  full result at ${artifact}/child.stderr\n`);
  const result=f.close(),manifest=JSON.parse(readFileSync(join(result.diagnostics!.path,'manifest.json'),'utf8'));
  const reference=manifest.references.find((row:{original:string})=>row.original===artifact);
  assert.equal(reference.state,'retained');assert.deepEqual(reference.logs,['blockers.log']);
  assert.equal(readFileSync(join(reference.retained,'child.stderr'),'utf8'),'failing child');
  assert.equal(result.diagnostics!.files,4096);assert.equal(result.diagnostics!.capped,true);
  assert.match(readFileSync(join(f.run,'blockers.log'),'utf8'),/kept /,'original log evidence remains intact');
  assert.ok(f.log.some(line=>line.includes('diagnostic references:')&&line.includes('manifest.json')));
});
test('a red retains bounded diagnostic paths and excludes dependency images and links',t=>{
  const f=fixture(t),root=f.temporary.path;
  for(const name of ['input.ts','stderr.txt','reproducer.c','core.fixture'])writeFileSync(join(root,name),name);
  mkdirSync(join(root,'oracle-dependencies'));const image=createRunOracleImage(f.temporary,f.home,join(root,'oracle-dependencies/tree'));
  writeFileSync(join(image,'payload'),'large rebuildable input');writeFileSync(join(root,'oracle-dependencies/stderr'),'capture failure');
  symlinkSync('/etc/passwd',join(root,'outside'));
  const result=f.close(),kept=result.diagnostics!;
  assert.equal(existsSync(root),false);assert.equal(kept.files,5);assert.equal(kept.capped,false);
  for(const name of ['input.ts','stderr.txt','reproducer.c','core.fixture'])assert.equal(readFileSync(join(kept.path,'files',name),'utf8'),name);
  assert.equal(existsSync(join(kept.path,'files/outside')),false);assert.equal(existsSync(join(kept.path,'files/oracle-dependencies/tree')),false);
  assert.equal(readFileSync(join(kept.path,'files/oracle-dependencies/stderr'),'utf8'),'capture failure');
  assert.equal(JSON.parse(readFileSync(join(kept.path,'manifest.json'),'utf8')).original_root,root);
});
test('one diagnostic filesystem barrier precedes the manifest, receipt and publication',t=>{
  const f=fixture(t);mkdirSync(join(f.temporary.path,'nested'));
  writeFileSync(join(f.temporary.path,'nested/input.ts'),'failing input');
  writeFileSync(join(f.temporary.path,'stderr.txt'),'complete stderr');
  let barriers=0,prepared=false;
  const kept=f.close(false,{probe:request=>{
    barriers++;
    assert.equal(request.command,'sync');assert.deepEqual(request.args.slice(0,2),['-f','--']);
    assert.equal(request.args.length,3);const stage=request.args[2]!;
    assert.equal(readFileSync(join(stage,'files/nested/input.ts'),'utf8'),'failing input');
    assert.equal(readFileSync(join(stage,'files/stderr.txt'),'utf8'),'complete stderr');
    assert.equal(existsSync(join(stage,'manifest.json')),false);
    assert.equal(JSON.parse(readFileSync(f.file,'utf8')).diagnostics,undefined);
    return infrastructureProbe(request);
  },checkpoint:(phase,directory)=>{
    if(phase!=='prepared')return;
    prepared=true;assert.equal(barriers,1);
    assert.equal(JSON.parse(readFileSync(f.file,'utf8')).diagnostics.stage,directory);
    assert.equal(JSON.parse(readFileSync(join(directory,'manifest.json'),'utf8')).files,2);
  }}).diagnostics!;
  assert.equal(barriers,1);assert.equal(prepared,true);assert.equal(kept.files,2);
  assert.equal(readFileSync(join(kept.path,'files/nested/input.ts'),'utf8'),'failing input');
  assert.equal(existsSync(f.temporary.path),false);
});
test('a failed diagnostic filesystem barrier preserves the original tmp for retry',t=>{
  const f=fixture(t);writeFileSync(join(f.temporary.path,'stderr.txt'),'original stderr');
  let stage='';
  assert.throws(()=>f.close(false,{probe:request=>{
    stage=request.args[2]!;throw Error('fixture diagnostic flush failed');
  }}),/fixture diagnostic flush failed/);
  assert.equal(readFileSync(join(f.temporary.path,'stderr.txt'),'utf8'),'original stderr');
  assert.equal(readFileSync(join(stage,'files/stderr.txt'),'utf8'),'original stderr');
  assert.equal(existsSync(join(stage,'manifest.json')),false);
  assert.equal(JSON.parse(readFileSync(f.file,'utf8')).diagnostics,undefined);
  assert.equal(existsSync(join(f.run,'diagnostics-'+f.token)),false);assert.deepEqual(f.log,[]);
  const kept=f.close().diagnostics!;
  assert.equal(readFileSync(join(kept.path,'files/stderr.txt'),'utf8'),'original stderr');
  assert.equal(kept.files,1);assert.equal(existsSync(f.temporary.path),false);
});
test('the diagnostic byte and file caps are explicit and logged',t=>{
  for(const options of [{capBytes:3,capFiles:10},{capBytes:100,capFiles:1}]){
    const f=fixture(t);writeFileSync(join(f.temporary.path,'a.txt'),'one');writeFileSync(join(f.temporary.path,'b.txt'),'two');
    const result=f.close(false,options),d=result.diagnostics!;
    assert.equal(d.capped,true);assert.ok(d.bytes<=options.capBytes);assert.ok(d.files<=options.capFiles);assert.ok(f.log.some(line=>line.includes('diagnostic cap hit')));
    assert.equal(existsSync(f.temporary.path),false);
  }
});
test('diagnostic retention preserves non-UTF8 names as filesystem bytes',t=>{
  const f=fixture(t),name=Buffer.from([0x61,0xff]),source=Buffer.concat([Buffer.from(f.temporary.path+'/'),name]);
  writeFileSync(source,'diagnostic');const kept=f.close().diagnostics!;
  assert.equal(readFileSync(Buffer.concat([Buffer.from(kept.path+'/files/'),name]),'utf8'),'diagnostic');assert.equal(existsSync(f.temporary.path),false);
});
test('a retained manifest.json cannot collide with retention metadata',t=>{
  const f=fixture(t);writeFileSync(join(f.temporary.path,'manifest.json'),'original diagnostic');
  const kept=f.close().diagnostics!;
  assert.equal(readFileSync(join(kept.path,'files/manifest.json'),'utf8'),'original diagnostic');
  assert.equal(JSON.parse(readFileSync(join(kept.path,'manifest.json'),'utf8')).original_root,f.temporary.path);
});
test('interrupted diagnostic publication resumes without retaining tmp',t=>{
  for(const cut of ['copying','prepared','published'] as const){
    const f=fixture(t);writeFileSync(join(f.temporary.path,'stderr.txt'),'complete diagnostic');
    assert.throws(()=>f.close(false,{checkpoint:(phase,directory)=>{
      if(phase!==cut)return;
      if(phase==='copying')writeFileSync(join(directory,'files/stderr.txt'),'partial');
      throw Error('interrupted diagnostic publication');
    }}),/interrupted diagnostic publication/);
    assert.equal(readFileSync(join(f.temporary.path,'stderr.txt'),'utf8'),'complete diagnostic');
    const kept=f.close().diagnostics!;
    assert.equal(readFileSync(join(kept.path,'files/stderr.txt'),'utf8'),'complete diagnostic');
    assert.equal(kept.files,1);assert.equal(existsSync(f.temporary.path),false);
  }
});
test('replaced or future diagnostic publications keep the original tmp',t=>{
  for(const change of ['staged','published','future'] as const){
    const f=fixture(t);writeFileSync(join(f.temporary.path,'stderr.txt'),'original');
    assert.throws(()=>f.close(false,{checkpoint:(phase)=>{if(phase===(change==='published'?'published':'prepared'))throw Error('interrupt');}}),/interrupt/);
    const receipt=JSON.parse(readFileSync(f.file,'utf8'));
    if(change==='future'){receipt.diagnostics.version=999;durableRecord(f.file,receipt);}
    else{const path=change==='staged'?receipt.diagnostics.stage:receipt.diagnostics.result.path;renameSync(path,path+'-original');mkdirSync(path);}
    assert.throws(()=>f.close(),/publication|version|ENOENT/);
    assert.equal(readFileSync(join(f.temporary.path,'stderr.txt'),'utf8'),'original');assert.equal(f.log.length,0);
  }
});
test('tmp, parent, token, alias and future receipt mismatches remove nothing',t=>{
  for(const change of ['tmp','parent','token','alias','future','creation','closed'] as const){
    const f=fixture(t);writeFileSync(join(f.temporary.path,'keep'),'untouched');
    if(change==='tmp'){renameSync(f.temporary.path,f.temporary.path+'-original');mkdirSync(f.temporary.path);}
    if(change==='parent'){f.r.parent.ino++;durableRecord(f.file,f.r);}
    if(change==='token')writeFileSync(join(f.temporary.path,'.nts-run-token'),'wrong');
    if(change==='alias'){renameSync(f.temporary.path,f.temporary.path+'-original');symlinkSync(f.temporary.path+'-original',f.temporary.path);}
    if(change==='future')durableRecord(f.file,{...f.r,version:999});
    if(change==='creation')durableRecord(f.file,{...f.r,temporary:{...f.temporary,creation:{...f.temporary.creation!,token:randomUUID()}}});
    if(change==='closed')durableRecord(f.file,{...f.r,closed:null});
    assert.throws(()=>f.close(),/identity|replaced|token|version/);assert.equal(existsSync(f.temporary.path),true);assert.equal(f.log.length,0);
  }
});
test('a live unit holder and a substituted backstop cannot authorize removal',t=>{
  const f=fixture(t);
  assert.throws(()=>f.close(false,{units:[{unit:'holder.service',workingDirectory:f.temporary.path,rootDirectory:'',commands:[]}]}),/owns/);
  assert.throws(()=>f.close(false,{backstop:true}),/unit mismatch/);assert.equal(existsSync(f.temporary.path),true);
  mkdirSync(join(f.run,'peer'));writeFileSync(join(f.run,'peer/keep'),'untouched');
  assert.throws(()=>closeRunTemporary(f.file,randomUUID(),f.home,false,f.host,{units:[]}),/token/);
  assert.equal(readFileSync(join(f.run,'peer/keep'),'utf8'),'untouched');
});
test('a holder appearing during byte measurement still refuses removal',t=>{
  const f=fixture(t);let appeared=false;
  const host={...f.host,allocatedBytes:()=>{appeared=true;return 8192;},unitUsers:()=>appeared?
    {kind:'fixed' as const,units:[{unit:'late-holder.service',workingDirectory:f.temporary.path,rootDirectory:'',commands:[]}]}:f.host.unitUsers()};
  assert.throws(()=>closeRunTemporary(f.file,f.token,f.home,true,host,{log:line=>f.log.push(line)}),/late-holder.service owns/);
  assert.equal(existsSync(f.temporary.path),true);assert.deepEqual(f.log,[]);
});
test('the closer consumes its owned unit observation and refuses a missing view',t=>{
  const f=fixture(t);
  ownMemory(join(f.home,'observations'),{unitUsers:{kind:'fixed',units:[{unit:'owned.service',workingDirectory:f.temporary.path,rootDirectory:'',commands:[]}]}});
  assert.throws(()=>f.close(),/owned.service owns/);assert.equal(existsSync(f.temporary.path),true);
  const packet=JSON.parse(readFileSync(f.env.NTS_HOST_OBSERVATIONS!,'utf8'));delete packet.unitUsers;durableRecord(f.env.NTS_HOST_OBSERVATIONS!,packet);
  assert.throws(()=>f.close(),/host observation unitUsers/);assert.equal(existsSync(f.temporary.path),true);
  ownMemory(join(f.home,'observations'),{unitUsers:{kind:'fixed',units:[]}});
  f.close(true);assert.equal(existsSync(f.temporary.path),false);
});
test('malformed process birth cannot authorize cleanup',t=>{
  for(const owner of ['', 'boot 1 1', '00000000-0000-0000-0000-000000000000 0 1',
    '00000000-0000-0000-0000-000000000000 9007199254740992 1', '00000000-0000-0000-0000-000000000000 1 0']){
    const f=fixture(t);durableRecord(f.file,{...f.r,owner});
    assert.throws(()=>f.close(),/identity|birth|owner/);assert.equal(existsSync(f.temporary.path),true);assert.deepEqual(f.log,[]);
  }
});
test('live process users and unregistered historical scratch remain untouched',t=>{
  const f=fixture(t),processes=treeProcessFixture(t);
  symlinkSync(join(f.temporary.path,'input.ts'),join(processes.task,'fd/3'));
  const memory=ownMemory(join(f.home,'held-observations'),{processUsers:{kind:'proc',root:processes.proc}});
  assert.throws(()=>closeRunTemporary(f.file,f.token,f.home,false,hostObservations(memory),{units:[]}),/process 42 owns fd/);
  const oldRun=join(f.home,'.cache/historical');mkdirSync(join(oldRun,'tmp'),{recursive:true});writeFileSync(join(oldRun,'tmp/keep'),'old bytes');
  const old=captureRunTemporary(oldRun,undefined,f.home);
  assert.throws(()=>ownRunTemporary(old,f.env,f.host),/not created for this lifetime/);
  assert.equal(readFileSync(join(old.path,'keep'),'utf8'),'old bytes');
});
test("private run scratch closes beside a same-rank unreadable outsider and refuses one inside the run",t=>{
  const rank='/user.slice/user-1000.slice/user@1000.service/nts.slice/nts-ragentjob.slice';
  const owner=`${rank}/fixture.service`,step=`${rank}/nts-run-step.scope`,steps=`${rank}/nts-run-steps.slice`;
  const setup=()=>{
    const f=fixture(t),processes=treeProcessFixture(t),observer=join(processes.proc,String(process.pid));
    // The closer runs in the run's own rank slice, beside the outsider (#1587).
    mkdirSync(observer);writeFileSync(join(observer,'cgroup'),`0::${owner}\n`);
    durableRecord(f.file,{...f.r,bindings:[{unit:'nts-run-step.scope',boundTo:'fixture.service'},{unit:'nts-run-collected.scope',boundTo:'fixture.service'},
      {unit:'nts-run-steps.slice',boundTo:'fixture.service'}]});
    const memory=(units:{unit:string;controlGroup?:string}[])=>ownMemory(join(f.home,'observations'),{processUsers:{kind:'proc',root:processes.proc},
      unitUsers:{kind:'fixed',units:units.map(row=>({workingDirectory:'',rootDirectory:'',commands:[],...row}))}});
    memory([{unit:'fixture.service',controlGroup:owner},{unit:'nts-run-step.scope',controlGroup:step},{unit:'nts-run-steps.slice',controlGroup:steps}]);
    // The test scratch removes this proc tree only once its fd folder is readable again.
    const descriptors=join(processes.task,'fd');chmodSync(descriptors,0);
    return {f,processes,memory,cgroup:(group:string)=>writeFileSync(join(processes.task,'cgroup'),`0::${group}\n`),done:()=>chmodSync(descriptors,0o700)};
  };
  const each=(body:(case_:ReturnType<typeof setup>)=>void)=>{const case_=setup();try{body(case_);}finally{case_.done();}};
  each(({f,processes,cgroup})=>{
    const imageParent=join(f.temporary.path,'oracle-dependencies');mkdirSync(imageParent);
    const image=createRunOracleImage(f.temporary,f.home,join(imageParent,'tree'));
    const outsider=`${rank}/nts-1586-nondumpable.service`,cwd=join(processes.task,'cwd');cgroup(outsider);
    rmSync(cwd);symlinkSync(image,cwd);
    assert.throws(()=>f.close(true),{message:`process 42 owns cwd in ${image}`},'a readable holder outside the run still owns it');
    rmSync(cwd);symlinkSync('/outside',cwd);
    assert.throws(()=>discardRunTemporary(f.temporary,f.home,f.host),/keeps unreadable process 42.*EACCES/,'an unscoped scan keeps it');
    assert.equal(existsSync(image),true);
    assert.equal(f.close(true).state,'removed after green');
    assert.equal(existsSync(f.temporary.path),false);
    const removing=f.log.findIndex(line=>line.startsWith('gate tmp: removing run='));
    assert.ok(removing>0);
    const excluded=f.log[removing+1]!;
    assert.match(excluded,/excluded unreadable pid 42 "worker" outside the run's cgroups.*EACCES.*scandir/);
    assert.ok(excluded.includes(outsider)&&excluded.includes(join(processes.task,'fd')),excluded);
    assert.ok(f.log.at(-1)?.startsWith('gate tmp: removed run='));
  });
  // Inside the run: the owner's unit and a descendant, a bound scope, a
  // recorded binding the unit view no longer shows whose cgroup remains, and
  // units a bound slice started that the receipt does not list one by one.
  for(const group of [owner,`${owner}/payload`,step,`${rank}/nts-run-collected.scope`,`${steps}/nts-run-step-7.service`,`${steps}/nts-run-step-8.scope`])each(({f,cgroup})=>{
    cgroup(group);
    assert.throws(()=>f.close(),new RegExp(`keeps unreadable process 42: live unreadable process inside the run 42; cgroup ${group}: EACCES`),group);
    assert.equal(existsSync(f.temporary.path),true);
  });
  // A unit view that loses the owner's cgroup cannot shrink the run: the
  // unit's name still claims it.
  each(({f,memory,cgroup})=>{
    memory([]);cgroup(owner);
    assert.throws(()=>f.close(),/live unreadable process inside the run 42/);assert.equal(existsSync(f.temporary.path),true);
  });
  // A tmp that is no longer private refuses every unreadable holder, in an
  // nts rank, a terminal scope or the user manager's own, where the pool and
  // reclamation scans would ignore it.
  for(const group of [`${rank}/nts-1586-nondumpable.service`,'/user.slice/user-1000.slice/user@1000.service/app.slice/tmux-spawn-42.scope',
    '/user.slice/user-1000.slice/user@1000.service/init.scope'])each(({f,cgroup})=>{
    cgroup(group);chmodSync(f.temporary.path,0o755);
    try{
      assert.throws(()=>f.close(),new RegExp(`keeps unreadable process 42: live unreadable process beside a run temporary that is not private 42; cgroup ${group.replace(/[.@]/g,'\\$&')}: EACCES`),group);
      assert.equal(existsSync(f.temporary.path),true);
    }finally{chmodSync(f.temporary.path,0o700);}
  });
});
/** Ends a direct child holder through its own handle: close its stdin, wait
 * on its exit, and SIGKILL it through the handle only past a bound. */
async function drainChild(child:ChildProcess|undefined):Promise<void>{
  if(!child||child.exitCode!==null||child.signalCode!==null)return;
  const exited=once(child,'exit');child.stdin?.end();
  try{await waitFor('non-dumpable outsider exit',()=>child.exitCode!==null||child.signalCode!==null,{timeoutMs:10_000});}
  catch{child.kill('SIGKILL');}
  await exited;
}
type LiveHolder={unit:string;env:NodeJS.ProcessEnv;outsider?:ChildProcess;completion?:Promise<unknown>};
/**
 * Kernel wiring control: the closer reads the real process and the real user
 * manager; the owner unit keeps its own fixture observations. A live
 * non-dumpable holder blocks other runs' closes until this rule lands, so the
 * body itself stops the owner unit and drains its direct child before any
 * after hook, and drains the child even when stopping the unit throws. The
 * owner unit starts with --no-block, so its accounting monitor ends in a
 * completion this body joins last: a manager outage it observes is reported
 * here, typed, never as a stray rejection after the test.
 */
async function liveNonDumpable(t:TestContext,place:'outside'|'inside',stopUnit:(unit:string,env:NodeJS.ProcessEnv)=>void,held:Partial<LiveHolder>={},
  beforeStop:(env:NodeJS.ProcessEnv)=>void=()=>{}):Promise<void>{
  const home=testScratch(t,'temporary-non-dumpable'),env=fixtureEnvironment(t,ownMemory(join(home,'observations'),{allocated:{kind:'live'}})),ready=join(home,'ready.json');
  durableRecord(join(home,'environment.json'),env);
  const executable=buildNonDumpable(home,env),unit=`nts-1587-tmp-${randomUUID()}.service`;
  Object.assign(held,{unit,env});
  let stopped=false,primary:unknown;
  try{
    if(place==='outside'){
      const child=spawn(executable,[home],{env,stdio:['pipe','pipe','inherit']});held.outsider=child;let out='';
      child.stdout!.on('data',bytes=>{out+=String(bytes);});
      await waitFor('non-dumpable outsider readiness',()=>out.includes('ready\n'),{stopped:()=>child.exitCode===null?undefined:'child exited '+child.exitCode});
    }
    const start=spawnTestUnit(['--no-block','--collect',`--unit=${unit}`,'-p','CPUWeight=20','-p','LimitCORE=0',...systemdEnvironment(env),process.execPath,
      fileURLToPath(new URL('./run-temporary-lifetime-fixture.ts',import.meta.url)),home,place==='inside'?'hold-child':'signal',ready,...(place==='inside'?[executable]:[])], { env });
    held.completion=start.completion;
    assert.equal(start.status,0,start.stderr);
    await waitFor('temporary owner readiness',()=>existsSync(ready));
    const row=JSON.parse(readFileSync(ready,'utf8')) as {run:string;receipt:string;token:string;child?:number};
    const pid=place==='inside'?row.child!:held.outsider!.pid!;
    const group=processCgroup(pid).trim().replace(/^0::/,'');
    assert.equal(group.split('/').includes(unit),place==='inside',group);
    const closer=fixtureEnvironment(t,ownMemory(join(home,'closer-observations'),{allocated:{kind:'live'},processUsers:{kind:'live',pids:[pid]},unitUsers:{kind:'live'}}));
    const log:string[]=[],close=()=>closeRunTemporary(row.receipt,row.token,home,true,hostObservations(closer),{log:line=>log.push(line)});
    if(place==='outside'){
      assert.equal(close().state,'removed after green');
      assert.equal(existsSync(join(row.run,'tmp')),false);
      assert.ok(log.some(line=>line.includes(`excluded unreadable pid ${pid} "non-dumpable" outside the run's cgroups`)&&line.includes(group)),log.join('\n'));
    }else{
      assert.throws(close,new RegExp(`keeps unreadable process ${pid}: live unreadable process inside the run ${pid}; cgroup ${group.replace(/[.@]/g,'\\$&')}: EACCES`));
      assert.equal(existsSync(join(row.run,'tmp')),true);
    }
    beforeStop(env);
    stopUnit(unit,env);stopped=true;
    await waitFor('authenticated temporary disposal',()=>Boolean(JSON.parse(readFileSync(row.receipt,'utf8')).closed));
    assert.equal(existsSync(join(row.run,'tmp')),false);
  }catch(error){primary=error;throw error;}
  finally{
    // A failed stop never outranks the body's own failure, and never skips the drain.
    try{if(!stopped)stopUnit(unit,env);}
    catch(error){if(primary===undefined)throw error;}
    finally{
      await drainChild(held.outsider);
      try{await held.completion;}catch(error){if(primary===undefined)throw error;}
    }
  }
}
const stopTestUnit=(unit:string,env:NodeJS.ProcessEnv)=>{
  const stopped=testUserManager('systemctl', ['stop',unit], { env });assert.equal(stopped.status,0,stopped.stderr);
};
for(const place of ['outside','inside'] as const)test(`a real non-dumpable process ${place} the run's unit ${place==='outside'?'leaves its tmp removable':'keeps its tmp'}`,async t=>{
  await liveNonDumpable(t,place,stopTestUnit);
});
test('a user manager lost after readiness still drains the live outsider and reports the outage typed',async t=>{
  // After readiness the fixture's own manager view points at a bus that
  // refuses connections: the stop and the unit's accounting monitor both fail
  // as a real outage would, through the same env object. With no runtime
  // directory the manager is reached through the session bus address, here an
  // abstract socket nobody listens on: no socket file, so no path length bound.
  const held:Partial<LiveHolder>={},saved:Record<string,string|undefined>={};
  const lose=(env:NodeJS.ProcessEnv)=>{
    for(const key of ['XDG_RUNTIME_DIR','DBUS_SESSION_BUS_ADDRESS'])saved[key]=env[key];
    delete env.XDG_RUNTIME_DIR;env.DBUS_SESSION_BUS_ADDRESS='unix:abstract=nts-lost-user-bus-'+randomUUID();
  };
  try{
    await assert.rejects(liveNonDumpable(t,'outside',stopTestUnit,held,lose),UserBusUnreachableError);
    assert.ok(held.outsider,'the outsider started');
    assert.ok(held.outsider.exitCode!==null||held.outsider.signalCode!==null,'the outsider is gone when the failure reaches the test');
    await assert.rejects(held.completion!,UserBusUnreachableError,'the monitor reports the outage typed through the joined completion');
  }finally{
    if(held.env)for(const [key,value] of Object.entries(saved))if(value===undefined)delete held.env[key];else held.env[key]=value;
    if(held.unit){
      const show=(property:string)=>testUserManager('systemctl',['show',held.unit!,'-p',property,'--value'],{env:held.env}).stdout.trim();
      // The lost monitor could not release the slice that keeps its unit loaded.
      const holder=accountingHolder(show('Description'));
      for(const unit of [held.unit,holder])testUserManager('systemctl', ['stop',unit], { env:held.env });
      await waitFor('systemd to forget the unit',()=>show('LoadState')==='not-found');
    }
  }
});
for(const mode of ['green','red','signal','forced','force-copy'] as const)test(`the real unit's ${mode} exit removes tmp and preserves red diagnostics`,async t=>{
  // Kernel wiring control: the allocated-byte view is explicitly live, while
  // holders and every admission observation still belong to this fixture.
  const home=testScratch(t,'temporary-unit'),env=fixtureEnvironment(t,ownMemory(join(home,'observations'),{allocated:{kind:'live'}})),ready=join(home,'ready.json');
  durableRecord(join(home,'environment.json'),env);
  if(mode==='force-copy'){
    assert.equal(spawnTest('mkfifo',[join(home,'pause')],{env,encoding:'utf8'}).status,0);
    const pause=openSync(join(home,'pause'),constants.O_RDWR|constants.O_NONBLOCK);t.after(()=>closeSync(pause));
  }
  const unit=`nts-841-tmp-${randomUUID()}.service`;
  t.after(()=>{testUserManager('systemctl', ['stop',unit], { env });});
  const start=spawnTestUnit(['--collect',`--unit=${unit}`,'-p','CPUWeight=20','-p','LimitCORE=0',
    ...(['forced','force-copy'].includes(mode)?['-p','KillSignal=SIGKILL']:[]),...systemdEnvironment(env),process.execPath,
    fileURLToPath(new URL('./run-temporary-lifetime-fixture.ts',import.meta.url)),home,mode,ready], { env });
  assert.equal(start.status,0,start.stderr);
  await waitFor('temporary owner readiness',()=>existsSync(ready));
  const row=JSON.parse(readFileSync(ready,'utf8')) as {run:string;receipt:string};
  if(['signal','forced','force-copy'].includes(mode)){
    const backstop=JSON.parse(readFileSync(row.receipt,'utf8')).backstop as string;
    const armed=testUserManager('systemctl', ['show',backstop,'--property=ActiveState','--value'], { env });
    assert.equal(armed.stdout.trim(),'active','the cleanup unit must finish activation before payload readiness');
    const stopped=testUserManager('systemctl', ['stop',unit], { env });assert.equal(stopped.status,0,stopped.stderr);
  }
  await waitFor('authenticated temporary disposal',()=>Boolean(JSON.parse(readFileSync(row.receipt,'utf8')).closed));
  const backstop=JSON.parse(readFileSync(row.receipt,'utf8')).backstop as string;
  for(const name of [unit,backstop])await waitFor('unit completion '+name,()=>{const state=testUserManager('systemctl', ['show',name,'--property=ActiveState','--value'], { env });return /^(inactive|failed)\s*$/.test(state.stdout);});
  const closed=JSON.parse(readFileSync(row.receipt,'utf8')).closed;
  assert.equal(existsSync(join(row.run,'tmp')),false);assert.ok(closed.bytes>0);
  if(mode==='green')assert.equal(closed.diagnostics,undefined);
  else {
    assert.equal(readFileSync(join(closed.diagnostics.path,'files/stderr.txt'),'utf8'),'controlled stderr');
    assert.ok(readFileSync(join(row.run,'temporary.log'),'utf8').includes('diagnostic skipped:'),'mode-000 directory was logged and disposal continued');
  }
});

test("the backstop joins its owner's slice through the join check, and an owner with no slice keeps the manager's default",()=>{
  const placed:string[]=[];
  assert.deepEqual(backstopSliceProperties('',slice=>{placed.push(slice);}),[]);
  assert.equal(placed.length,0,'no slice named: nothing is placed, as before #1586');
  // A service and a scope report their slice the same way; either one's
  // slice is joined, never started.
  for(const slice of ['app.slice','nts-ragentjob-r1a2b3c4d.slice'] as string[])
    assert.deepEqual(backstopSliceProperties(slice,at=>{placed.push(at);}),[['Slice','s',slice]]);
  assert.deepEqual(placed,['app.slice','nts-ragentjob-r1a2b3c4d.slice']);
  const shown=(text:string)=>(()=>({pid:0,output:[],stdout:text,stderr:'',status:0,signal:null}) as SpawnSyncReturns<string>);
  const join=(text:string)=>(slice:string)=>{requirePlacement(slice,'join',shown(text));};
  assert.deepEqual(backstopSliceProperties('app.slice',join('')),[['Slice','s','app.slice']],'a lasting slice needs no hold');
  assert.deepEqual(backstopSliceProperties('nts-ragentjob-r1a2b3c4d.slice',join('LoadState=loaded\nActiveState=active\nBindsTo=nts-owner.service\nInvocationID=a\n')),
    [['Slice','s','nts-ragentjob-r1a2b3c4d.slice']]);
  assert.throws(()=>backstopSliceProperties('nts-ragentjob-r1a2b3c4d.slice',join('LoadState=not-found\nActiveState=inactive\nBindsTo=\nInvocationID=\n')),/created implicitly/);
  assert.throws(()=>backstopSliceProperties('owner.service'),/not a slice unit name/);
});

// Kernel wiring control (#1586): a crashed owner's backstop shares that
// owner's slice, under a memory limit, and still removes its run temporary
// before the slice's stop returns, for a service and for a scope owner.
const OWNER_SLICE_MAX=256*2**20;
type SlicedOwner={home:string;slice:string;teardown:()=>Promise<void>};
async function slicedOwnerControl(t:{after(fn:()=>void|Promise<void>):void},kind:'service'|'scope',
  {expectedSlice=slice=>slice,started}:{expectedSlice?:(slice:string)=>string;started?:(owner:SlicedOwner)=>void}={}):Promise<void>{
  const home=newTestScratch('temporary-slice'),slice=newToolingSlice(true,process.env),runs=join(home,'.cache/runs/forced');
  let env:NodeJS.ProcessEnv|undefined,placed:string|undefined,ended:Promise<unknown>|undefined,stopped:(()=>string|undefined)|undefined;
  // One ordered teardown, registered before anything it undoes: the slice
  // (the owner and its backstop), its launch client, the backstop's state,
  // then the scratch with the fixture's mode-000 diagnostics.
  const teardown=ownedSliceTeardown({env:()=>env,slice:()=>placed,runs:()=>[runs],joins:()=>ended?[ended]:[],scratch:home});
  registerOwnedTeardown(t,teardown);started?.({home,slice,teardown});
  env=fixtureEnvironment(t,ownMemory(join(home,'observations'),{allocated:{kind:'live'}}));
  const ready=join(home,'ready.json');durableRecord(join(home,'environment.json'),env);
  placed=slice;startBoundSlice(slice,requireOwnUnit(),{rank:'agent',max:OWNER_SLICE_MAX});
  const unit=`nts-1586-tmp-${randomUUID()}.${kind}`;
  const command=[process.execPath,fileURLToPath(new URL('./run-temporary-lifetime-fixture.ts',import.meta.url)),home,'forced',ready];
  if(kind==='service'){
    const start=spawnTestUnit(['--collect',`--unit=${unit}`,`--slice=${slice}`,'-p','CPUWeight=20','-p','LimitCORE=0',...systemdEnvironment(env),...command],{env});
    assert.equal(start.status,0,start.stderr);
  }else ({ended,stopped}=startTestUnit(['--scope','--collect','--quiet',`--unit=${unit}`,`--slice=${slice}`,'--',...command],{env}));
  // A launcher that ends first (the manager never started the scope, say)
  // stops the wait at once, and its own outcome, a typed host fault
  // included, is the one reported.
  try{await waitFor('temporary owner readiness',()=>existsSync(ready),stopped?{stopped}:{});}
  catch(error){if(ended)await ended;throw error;}
  const row=JSON.parse(readFileSync(ready,'utf8')) as {run:string;receipt:string};
  const backstop=JSON.parse(readFileSync(row.receipt,'utf8')).backstop as string;
  const show=(name:string,property:string)=>testUserManager('systemctl',['show',name,'--property='+property,'--value'],{env}).stdout.trim();
  assert.equal(show(backstop,'Slice'),expectedSlice(slice),"the backstop joins its owner's slice");
  assert.equal(show(backstop,'ActiveState'),'active');
  // The owner dies with no close: only the backstop can remove its scratch.
  const killed=testUserManager('systemctl',['kill','--kill-whom=all','--signal=SIGKILL',unit],{env});
  assert.equal(killed.status,0,killed.stderr);
  if(ended)assert.notEqual(((await ended) as {status:number|null}).status,0,'the scope owner was killed');
  stopToolingSlice(slice);
  // No wait here: the slice's stop returned after the backstop's ExecStopPost.
  const closed=JSON.parse(readFileSync(row.receipt,'utf8')).closed as {state:string}|undefined;
  assert.equal(closed?.state,'removed after red',JSON.stringify(closed));
  assert.equal(existsSync(join(row.run,'tmp')),false);
  assert.equal(show(backstop,'ActiveState'),'inactive','the backstop ended cleanly, never refused or killed by its slice');
}
for(const kind of ['service','scope'] as const)test(`a SIGKILLed ${kind} owner's backstop removes its run temporary inside its slice's stop`,async t=>{
  await slicedOwnerControl(t,kind);
});
test("a failed placement assertion still stops the owner's slice and removes its scratch",async t=>{
  let owner:SlicedOwner|undefined;
  await assert.rejects(slicedOwnerControl(t,'service',{expectedSlice:()=>'nts-not-the-owner.slice',started:started=>{owner=started;}}),/joins its owner's slice/);
  assert.ok(owner);
  // The registered teardown, run now rather than at the test's end; it runs once.
  await owner.teardown();
  assert.equal(testUserManager('systemctl',['show',owner.slice,'--property=ActiveState','--value']).stdout.trim(),'inactive');
  assert.equal(existsSync(owner.home),false,'the scratch, its mode-000 diagnostics included, is removed');
});
