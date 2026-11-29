import { testUserManager, spawnTestUnit } from "./test-unit.ts";
// One gate process proves canonical handoff, owned observations, summary and drain.
import assert from 'node:assert/strict';
import {test} from 'node:test';
import {existsSync,mkdirSync,readFileSync,symlinkSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {gateEnvironment} from './canonical-environment.ts';
import {gateFixtureMemory,writeGateFixtureScript} from './fixed-members-fixture.ts';
import {copyModuleClosure} from './module-closure-fixture.ts';
import {runTemporaryIdentity} from './run-temporary.ts';
import {ENVIRONMENT_CONTEXT} from '../differential/oracle-seal/main.ts';
import {scratchRepo} from '../landing/scratch-repo.ts';
import {spawnTest} from './test-wait.ts';
import {fixtureEnvironment} from './test-environment.ts';
import {generatedJavaScript} from './generated-javascript.ts';
import {LEGACY_NATIVE_COUNTS_SKIP,STANDING_GATE_POLICY} from './verdict-policy.ts';

test('a runner reports its owned environment, diagnostics, capture costs and cleanup',t=>{
  const {dir:run,root,git}=scratchRepo(t,'canonical-runner'),gate=join(root,'tooling/gate');
  const memory=gateFixtureMemory(join(run,'memory'),root);
  mkdirSync(gate,{recursive:true});
  copyModuleClosure(['tooling/gate/run.mjs'],root);
  const preparation=new URL('./canonical-environment.ts',import.meta.url);
  writeFileSync(join(gate,'canonical-environment.ts'),generatedJavaScript(
    `export * from ${JSON.stringify(preparation.href)};
export async function sealOracleRun(planned) { return planned; }`));
  symlinkSync(new URL('./times.tsv',import.meta.url).pathname,join(gate,'times.tsv'));
  const quote=(value:string)=>"'"+value.replaceAll("'","'\\''")+"'";
  const listed=spawnTest('sh',[new URL('./all.sh',import.meta.url).pathname,'--list'],{encoding:'utf8'});
  assert.equal(listed.status,0,listed.stderr);
  const script=join(gate,'fixture-step.mjs');
  writeFileSync(script,generatedJavaScript(`import fs from 'node:fs';
import {durableRecord} from ${JSON.stringify(new URL('./durable-record.ts',import.meta.url).href)};
const env=process.env,cap=JSON.parse(env.NTS_ORACLE_DEPENDENCIES);
if(env.NTS_GATE_STEP==='native-counts'){
  console.log(${JSON.stringify(LEGACY_NATIVE_COUNTS_SKIP)});
  process.exit(77);
}
if(env.NTS_GATE_STEP==='on-device'){
  console.log('SKIP: no device');
  process.exit(77);
}
if(env.NTS_GATE_STEP==='rustfmt'){
  durableRecord(env.NTS_GATE_RUN_DIR+'/observed.json',env);
  for(const [nodeVersion,wallMs,peakBytes] of [['26.0.0',1234.5,1048576],['26.1.0',2345.5,2097152]]){
    const directory=cap.directory+'/node-'+nodeVersion;
    const owner={version:1,step:'rustfmt',nodeVersion,project:process.cwd(),directory,mode:'emit',inputsSha256:'a'.repeat(64)};
    fs.appendFileSync(cap.directory+'/oracle-owner-calls.jsonl',JSON.stringify(owner)+'\\n');
    fs.mkdirSync(directory,{recursive:true});
    durableRecord(directory+'/ready.json',{version:1,inputSet:{identity:{node:nodeVersion}},sourceRevision:cap.sourceRevision,
      lockfileSha256:cap.lockfileSha256,ownerStep:'rustfmt',cost:{wallMs,peakBytes}});
    for(const mode of ['cold','hit','hit'])
      fs.appendFileSync(env.NTS_GATE_RUN_DIR+'/oracle-dependency-calls.jsonl',JSON.stringify({version:1,step:'rustfmt',nodeVersion,
        directory,mode,pnpmSelectionCommands:0,wallMs:mode==='cold'?wallMs:1})+'\\n');
  }
}
`));
  writeGateFixtureScript(join(gate,'all.sh'),`#!/bin/sh
if [ "$1" = --list ]; then
cat <<'NAMES'
${listed.stdout.trim()}
NAMES
else
  exec ${quote(process.execPath)} ${quote(script)}
fi
`);
  const base={...fixtureEnvironment(t),HOME:join(run,'home'),JAVA_HOME:'/jdk with spaces'};
  const directory=join(base.HOME,'.cache/canary');
  const compiler=join(run,'fixture-nts');
  writeFileSync(compiler,'#!/bin/sh\nexit 99\n',{mode:0o755});
  const planned=gateEnvironment({...base,LANG:'en_US.UTF-8',NODE_OPTIONS:'--max-old-space-size=8192',PRIVATE_TOKEN:'hidden'},
    {run:directory,oracleRoot:root,owned:{...STANDING_GATE_POLICY,NTS_GATE_STEPS:'rustfmt records native-counts on-device',
      CARGO_TARGET_DIR:join(run,'target'),NTS_BIN:compiler,NTS_SUITE_BIN:compiler,...memory}});
  const cap=JSON.stringify({version:1,source:root,sourceRevision:git(['rev-parse','HEAD']),lockfileSha256:'a'.repeat(64),
    directory:join(planned.temporary.path,'oracle-dependencies'),admission:{kind:'gate',temporary:runTemporaryIdentity(planned.temporary)},ownerStep:null});
  mkdirSync(join(planned.temporary.path,'oracle-dependencies'));
  const handoff=JSON.parse(planned.env[ENVIRONMENT_CONTEXT]!);
  handoff.owned.NTS_ORACLE_DEPENDENCIES=cap;
  handoff.report.host.NTS_ORACLE_DEPENDENCIES=cap;
  const env={...planned.env,[ENVIRONMENT_CONTEXT]:JSON.stringify(handoff),NTS_ORACLE_DEPENDENCIES:cap};
  const unit='nts-1152-canonical-canary-'+run.split('/').pop()!+'.service';
  t.after(()=>{testUserManager('systemctl', ['stop',unit]);});
  const actual=spawnTestUnit(['--quiet','--pipe','--wait','--collect','--unit='+unit,
    '-p','LimitCORE=0','-p','Nice=19','-p','CPUWeight=20','-p','RuntimeMaxSec=90s','--working-directory='+root,
    ...Object.entries(env).flatMap(([key,value])=>value===undefined?[]:['--setenv='+key+'='+value]),
    'taskset','-c','0-3,6-31',process.execPath,join(gate,'run.mjs')], { env:fixtureEnvironment(t) });
  assert.equal(actual.status,0,actual.stdout+actual.stderr);
  const summary=JSON.parse(readFileSync(join(directory,"summary.json"),"utf8"));
  assert.equal(summary.environment.canonical,true);assert.equal(summary.environment.host.JAVA_HOME,planned.report.host.JAVA_HOME);
  assert.equal(summary.diagnostics.state,'complete');assert.equal(summary.diagnostics.sourceRun,directory);
  assert.deepEqual(summary.diagnostics.loopDelay,{count:0,maxMs:null,p99Ms:null});
  assert.equal(summary.diagnostics.pressureExposure.machine.stallUsec.cpu.some,0);
  assert.ok(readFileSync(join(directory,'diagnostics.jsonl'),'utf8').includes('run-diagnostics-complete'));
  assert.ok(summary.steps.every((row:{diagnostics?:{sourceRun:string;loopDelay:{count:number}}})=>row.diagnostics?.sourceRun===directory&&row.diagnostics.loopDelay.count===0));

  assert.equal(summary.steps[0].verdict,'PASS');
  assert.equal(summary.steps[0].exit,0);
  assert.equal(summary.steps[0].reason,'');
  const skips=summary.steps.filter((row:{verdict:string})=>row.verdict==='SKIPPED');
  assert.deepEqual(skips.map(({name,reason,accepted}:{name:string;reason:string;accepted?:boolean})=>({name,reason,accepted})),[
    {name:'native-counts',reason:LEGACY_NATIVE_COUNTS_SKIP,accepted:true},
    {name:'on-device',reason:'SKIP: no device',accepted:true},
  ]);
  assert.ok(readFileSync(skips[0].log,'utf8').includes(LEGACY_NATIVE_COUNTS_SKIP+'\n\nstep budget:'));
  const observed=JSON.parse(readFileSync(join(directory,"observed.json"),"utf8"));
  const tmp=join(directory,"tmp");
  assert.equal(summary.temporary.state,"removed after green");
  assert.equal(existsSync(tmp),false);
  assert.ok(readFileSync(join(directory,'temporary.log'),'utf8').includes(`gate tmp: removed run=${directory} path=${tmp} bytes=`));
  assert.equal(JSON.parse(observed.NTS_ORACLE_DEPENDENCIES).admission.kind,"gate","the actual runner chooses its gate context explicitly");
    assert.equal(summary.oracle_owners.status,"complete","owner observations must be captured before tmp disposal");
    assert.equal(summary.oracle_owners.emits,2);
    const owner=summary.steps.find((row:{name:string})=>row.name==="rustfmt");
    assert.equal(owner.oracle_capture.ownerStep,"rustfmt");
    assert.equal(owner.oracle_capture.images.length,2,"both owned runtime images must be recovered");
    assert.deepEqual(owner.oracle_capture.images.find((image:{nodeVersion:string})=>image.nodeVersion==="26.0.0").cost,{wallMs:1234.5,peakBytes:1048576});
    assert.deepEqual(owner.oracle_capture.images.find((image:{nodeVersion:string})=>image.nodeVersion==="26.1.0").cost,{wallMs:2345.5,peakBytes:2097152});
    assert.equal(owner.oracle_capture.calls.cold,2);assert.equal(owner.oracle_capture.calls.hits,4);
    assert.equal(summary.steps.filter((row:{oracle_capture?:unknown})=>row.oracle_capture).length,1,"the cached user's step does not own the build cost");
    const cached=summary.steps.find((row:{name:string})=>row.name==="records");
    assert.doesNotMatch(readFileSync(cached.log,"utf8"),/oracle dependency capture:/);
    const log=readFileSync(owner.log,"utf8");
    assert.equal(log.split("\n").filter(line=>line.startsWith("oracle dependency capture: ")).length,2,"each swallowed child cost reaches its owning step log exactly once");
    assert.match(log,/"wallMs":1234.5,"peakBytes":1048576/);
  assert.equal(observed.LANG,"C.UTF-8");assert.equal(observed.NODE_OPTIONS,undefined);assert.equal(observed.PRIVATE_TOKEN,undefined);assert.equal(observed.TMPDIR,join(directory,"tmp"));
  assert.doesNotMatch(actual.stdout,/PRIVATE_TOKEN=hidden|NODE_OPTIONS=--max-old-space-size=8192/);
});


