import { startTestUnit, testUserManager, spawnTestUnit } from "./test-unit.ts";
// One gate process proves canonical handoff, owned observations, summary and drain.
import assert from 'node:assert/strict';
import {createHash,randomUUID} from 'node:crypto';
import {test,type TestContext} from 'node:test';
import {existsSync,mkdirSync,readFileSync,symlinkSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {gateEnvironment} from './canonical-environment.ts';
import {ACCEPTED_BASE} from './accepted-revision-data.ts';
import {hostEnvironment} from './host-environment.ts';
import {gateFixtureMemory,writeGateFixtureScript} from './fixed-members-fixture.ts';
import {copyModuleClosure,overrideStagedModule} from './module-closure-fixture.ts';
import {runTemporaryIdentity} from './run-temporary.ts';
import {ENVIRONMENT_CONTEXT} from '../differential/oracle-seal/main.ts';
import {scratchRepo} from '../landing/scratch-repo.ts';
import {spawnTest,waitFor} from './test-wait.ts';
import {fixtureEnvironment} from './test-environment.ts';
import {generatedJavaScript} from './generated-javascript.ts';
import {LEGACY_NATIVE_COUNTS_SKIP,STANDING_GATE_POLICY} from './verdict-policy.ts';
import {admitLive,alive,JOB_ENV,processIdentity,readLine,readStarted,STARTED_VERSION,writeStarted} from './live-admission.ts';
import {hostObservations} from './host-observations.ts';
import {ownMemory} from './test-memory.ts';
import {writeCostHistory,historyFile,readCostHistory} from './step-scheduling.ts';
import {describeStatus,lineStatus} from './admit.ts';
import {RANK_SLICES} from './ranks.ts';

// The runner seals oracle dependencies through this stand-in, which records
// that it was called; the step script below is each step's whole command.
function stageRunner(t:TestContext,name:string,steps:string,stepScript:string,workspaceCompiler=false,standaloneArgs?:readonly string[],wrapped=false){
  const {dir:run,root,git}=scratchRepo(t,name),gate=join(root,'tooling/gate');
  const memory=gateFixtureMemory(join(run,'memory'),root);
  const acceptedBase=git(['rev-parse','refs/heads/main']);
  const foreign=standaloneArgs?scratchRepo(t,`${name}-foreign`):undefined;
  if(foreign)assert.notEqual(foreign.commit({'foreign':'foreign main'},'advance foreign main'),acceptedBase);
  mkdirSync(gate,{recursive:true});
  copyModuleClosure(['tooling/gate/run.mjs','tooling/gate/test-scratch.ts',...(wrapped?['tooling/gate/admit.ts']:[])],root);
  overrideStagedModule(root,'tooling/gate/canonical-environment.ts',staged=>generatedJavaScript(
    `export * from ${JSON.stringify(staged)};
import {writeFileSync} from 'node:fs';
${standaloneArgs?`import {gateEnvironment as prepare} from ${JSON.stringify(staged)};
export function gateEnvironment(env, options) {
  return prepare(env,{...options,owned:{...options.owned,...${JSON.stringify(memory)}}});
}`:''}
export async function sealOracleRun(planned) { writeFileSync(planned.env.NTS_GATE_RUN_DIR+'/sealed',''); return planned; }`));
  symlinkSync(new URL('./times.tsv',import.meta.url).pathname,join(gate,'times.tsv'));
  const quote=(value:string)=>"'"+value.replaceAll("'","'\\''")+"'";
  const listed=spawnTest('sh',[new URL('./all.sh',import.meta.url).pathname,'--list'],{encoding:'utf8'});
  assert.equal(listed.status,0,listed.stderr);
  const script=join(gate,'fixture-step.mjs');
  writeFileSync(script,generatedJavaScript(stepScript));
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
  const compiler=workspaceCompiler?join(run,'target','nts-dev','nts'):join(run,'fixture-nts');
  if(workspaceCompiler)mkdirSync(join(run,'target','nts-dev'),{recursive:true});
  writeFileSync(compiler,'#!/bin/sh\nexit 99\n',{mode:0o755});
  const prepared=()=>{
    const planned=gateEnvironment({...base,LANG:'en_US.UTF-8',NODE_OPTIONS:'--max-old-space-size=8192',PRIVATE_TOKEN:'hidden'},
      {run:directory,oracleRoot:root,owned:{...STANDING_GATE_POLICY,NTS_GATE_STEPS:steps,
        CARGO_TARGET_DIR:join(run,'target'),NTS_BIN:compiler,NTS_SUITE_BIN:compiler,...memory}});
    const cap=JSON.stringify({version:1,source:root,sourceRevision:acceptedBase,lockfileSha256:'a'.repeat(64),
      directory:join(planned.temporary.path,'oracle-dependencies'),admission:{kind:'gate',temporary:runTemporaryIdentity(planned.temporary)},ownerStep:null});
    mkdirSync(join(planned.temporary.path,'oracle-dependencies'));
    const handoff=JSON.parse(planned.env[ENVIRONMENT_CONTEXT]!);
    handoff.owned.NTS_ORACLE_DEPENDENCIES=cap;
    handoff.report.host.NTS_ORACLE_DEPENDENCIES=cap;
    return {planned,env:{...planned.env,[ENVIRONMENT_CONTEXT]:JSON.stringify(handoff),NTS_ORACLE_DEPENDENCIES:cap}};
  };
  const {env,planned}=foreign?{env:{...hostEnvironment(base),NTS_GATE_RUN_DIR:directory,GIT_DIR:join(foreign.root,'.git'),...(wrapped?memory:{})},planned:undefined}:prepared();
  const unit='nts-1152-canonical-canary-'+run.split('/').pop()!+'.service';
  t.after(()=>{testUserManager('systemctl', ['stop',unit]);});
  const args=['--quiet','--pipe','--wait','--collect','--unit='+unit,
    '-p','LimitCORE=0','-p','CPUWeight=20','--working-directory='+root,
    ...Object.entries(env).flatMap(([key,value])=>value===undefined?[]:['--setenv='+key+'='+value]),
    'taskset','-c','0-3,6-31',process.execPath,
    ...(wrapped?[join(gate,'admit.ts'),'--key','nested-gate','--',process.execPath]:[]),
    join(gate,'run.mjs'),...(standaloneArgs??[])];
  return {acceptedBase,args,directory,planned,memory,root,run};
}

function runnerFixture(...options:Parameters<typeof stageRunner>){
  const {acceptedBase,args,directory,planned,memory}=stageRunner(...options);
  const actual=spawnTestUnit(args,{env:fixtureEnvironment(options[0])});
  const summary=JSON.parse(readFileSync(join(directory,"summary.json"),"utf8"));
  const step=(name:string)=>summary.steps.find((row:{name:string})=>row.name===name);
  return {acceptedBase,actual,directory,planned,summary,step,memory,sealed:existsSync(join(directory,'sealed'))};
}

for(const args of [['records','test-host'],['records test-host']])test(`standalone gate captures its own main for ${args.length} step argument(s)`,t=>{
  const {acceptedBase,actual,directory,summary,memory}=runnerFixture(t,`accepted-base-${args.length}`,'records test-host',`
import {writeFileSync} from 'node:fs';
const env=process.env, key=${JSON.stringify(ACCEPTED_BASE)};
writeFileSync(env.NTS_GATE_RUN_DIR+'/accepted-'+env.NTS_GATE_STEP+'.json',JSON.stringify({
  base:env[key],owned:JSON.parse(env.NTS_GATE_ENV_CONTEXT).owned[key],foreign:env.GIT_DIR??null,
}));
`,false,args);
  assert.equal(actual.status,0,actual.stdout+actual.stderr);
  // The run's own process plans through the gateEnvironment this fixture
  // overrides, so it reads the fixture's observations and never the host's
  // (#1573: a bypassed seam passed until a foreign process was on the host).
  const settings=(actual.stdout+actual.stderr).split('\n').map(line=>line.trim());
  assert.ok(settings.includes('NTS_HOST_OBSERVATIONS='+memory.NTS_HOST_OBSERVATIONS),actual.stdout+actual.stderr);
  assert.deepEqual(summary.steps.map((row:{name:string})=>row.name).sort(),['records','test-host']);
  for(const name of ['records','test-host'])assert.deepEqual(JSON.parse(readFileSync(join(directory,`accepted-${name}.json`),'utf8')),
    {base:acceptedBase,owned:acceptedBase,foreign:null});
  // Control for the admitted run below: started in no job, its steps root in
  // their rank's slice.
  const rank=RANK_SLICES[summary.memory.priority as keyof typeof RANK_SLICES].slice(0,-6)+'-';
  for(const row of summary.steps)assert.ok(row.scope.slice.startsWith(rank),row.scope.slice);
});

// #1573: started the way admit.ts starts it (its job and the slice that job
// measures), the run roots every step's slice in that slice, so the job that
// names the steps measures them. A run that kept the job and lost the slice put
// its steps in a sibling rank slice, outside the job, and every oracle step was
// refused.
test('admit runs a nested gate with one charge while an unrelated contender waits',async t=>{
  const wait=JSON.stringify(new URL('./test-wait.ts',import.meta.url).href);
  const {args,directory,memory,run,root}=stageRunner(t,'admitted-run','records',`
import {existsSync,writeFileSync} from 'node:fs';
import {waitFor} from ${wait};
const directory=process.env.NTS_GATE_RUN_DIR;
writeFileSync(directory+'/nested-ready',process.env.${JOB_ENV});
await waitFor('nested step release',()=>existsSync(directory+'/nested-finish'));
`,false,['records'],true);
  const dir=memory.NTS_MEMORY_LEDGER, host=hostObservations(memory), GiB=2**30;
  // As in the full check, the candidate gets a private line while its
  // supervisor's whole-run entry stays in the machine line.
  const machine=ownMemory(join(run,'machine')).NTS_MEMORY_LEDGER, measuredRun=randomUUID();
  const owner=processIdentity(process.pid);
  assert.ok(owner);
  writeStarted(machine,{version:STARTED_VERSION,id:measuredRun,rank:'full-check',what:'full-check core',key:'full-check-core',
    owner,measure:{tree:process.pid},peakBytes:12*GiB,toCome:null,since:new Date().toISOString()});
  const machineBefore=readStarted(machine);
  const history=historyFile(memory);
  assert.equal(writeCostHistory(history,{jobs:[{key:'nested-gate',peak:6*GiB}],
    steps:[{name:'records',memory:{unit:'step',peak:8*GiB}}]}),undefined);
  ownMemory(join(run,'memory'),{availableKiB:8*GiB/1024});
  const unitEnv=fixtureEnvironment(t);
  const running=startTestUnit(args,{env:unitEnv});
  const ready=join(directory,'nested-ready'), finish=join(directory,'nested-finish');
  const abort=new AbortController();
  let contender:Promise<unknown>|undefined;
  try{
    await waitFor('outer gate job in its own line',()=>readStarted(dir).some(job=>job.key==='nested-gate'),{stopped:running.stopped});
    const [parent]=readStarted(dir);
    assert.ok(parent&&'cgroup' in parent.measure);
    contender=admitLive({dir,host,rank:'agent',what:'unrelated contender',signal:abort.signal,report:()=>{}}).catch(error=>{
      if(!abort.signal.aborted)throw error;
    });
    const waiters=()=>readLine(dir,alive);
    await waitFor('unrelated work waiting',()=>waiters().some(row=>row.what==='unrelated contender'),{stopped:running.stopped});
    const nestedWaiter=()=>waiters().find(row=>row.what.startsWith('records of gate run '));
    await waitFor('nested step starts or queues',()=>existsSync(ready)||nestedWaiter()!==undefined,{stopped:running.stopped});
    assert.equal(nestedWaiter(),undefined,`nested step queued behind its parent\n${describeStatus(lineStatus(memory))}`);
    assert.equal(readFileSync(ready,'utf8'),parent.id);
    const [visible]=lineStatus(memory).started;
    assert.deepEqual(readStarted(dir).map(entry=>entry.id),[parent.id]);
    assert.deepEqual(readStarted(machine),machineBefore);
    assert.deepEqual(readLine(machine,alive),[]);
    assert.ok(visible&&visible.nested_excess_bytes>0,describeStatus(lineStatus(memory)));
    assert.match(describeStatus(lineStatus(memory)),/nested excess/);
    // An outside caller presenting the real capability must still enter the line.
    const forged=startTestUnit([...args.slice(0,args.indexOf('taskset')).filter(arg=>!arg.startsWith('--unit=')),
      '--unit='+`nts-1101-forged-${run.split('/').pop()!}.service`, `--setenv=${JOB_ENV}=${parent.id}`,
      'taskset','-c','0-3,6-31',process.execPath,join(root,'tooling/gate/admit.ts'),'--key','forged-probe','--what','forged probe','--',process.execPath,'--version'],
      {env:unitEnv});
    const unit=`nts-1101-forged-${run.split('/').pop()!}.service`;
    try{
      await waitFor('forged claim waiting like unrelated work',()=>waiters().some(row=>row.what==='forged probe'),{stopped:forged.stopped});
      assert.deepEqual(readStarted(dir).map(entry=>entry.id),[parent.id]);
      testUserManager('systemctl',['stop',unit]);
      assert.match((await forged.ended).stderr,/not an ancestor.*waiting in its own line/);
    }finally{
      testUserManager('systemctl',['stop',unit]);
      await forged.ended;
    }
    writeFileSync(finish,'');
    const result=await running.ended;
    assert.equal(result.status,0,result.stdout+result.stderr);
    const summary=JSON.parse(readFileSync(join(directory,'summary.json'),'utf8'));
    assert.equal(summary.memory.job,parent.id);
    assert.ok(summary.steps[0].scope.group.startsWith(parent.measure.cgroup+'/'));
    // #1802: the job records what it measured, never the step's 8 GiB forecast
    // its nested run published, which stays a forecast miss in the log.
    const recorded=readCostHistory(history).jobs.get('nested-gate')?.observations.at(-1)?.peak??0;
    assert.ok(recorded>0&&recorded<8*GiB,`nested-gate recorded ${recorded} B`);
    await contender;
    assert.deepEqual(readStarted(dir),[]);
    assert.deepEqual(readStarted(machine),machineBefore);
  }finally{
    abort.abort();
    if(existsSync(directory))writeFileSync(finish,'');
    testUserManager('systemctl',['stop','nts-1152-canonical-canary-'+run.split('/').pop()!+'.service']);
    await running.ended;
    await contender;
  }
});

// What a step's command sees of the oracle, and an oracle entry it may start.
const observe=`import fs from 'node:fs';
import {durableRecord} from ${JSON.stringify(new URL('./durable-record.ts',import.meta.url).href)};
import {assertSealedOracleRun} from ${JSON.stringify(new URL('../differential/oracle-seal/main.ts',import.meta.url).href)};
const env=process.env;
durableRecord(env.NTS_GATE_RUN_DIR+'/observed-'+env.NTS_GATE_STEP+'.json',{dependencies:env.NTS_ORACLE_DEPENDENCIES??null,
  declined:JSON.parse(env.NTS_GATE_ENV_CONTEXT).oracleDeclined??null});
if(env.NTS_GATE_STEP==='records')assertSealedOracleRun(env);
`;
const undeclared=/gate step records is treeOnly in tooling\/gate\/step-table\.mjs, which declares that it uses no oracle, but it started an oracle run/;

const freshCompiler="#!/bin/sh\nprintf '%s\\n' fresh\n";
for(const mode of ['published','missing','inconsistent'] as const)test(`a tests-only summary handles the ${mode} workspace compiler receipt`,t=>{
  const {actual,directory,planned,summary,step}=runnerFixture(t,`workspace-pin-${mode}`,'tests',`
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {readFileSync,rmSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {spawnSync} from 'node:child_process';
import {durableRecord} from './durable-record.ts';
import {pinWorkspaceTestCompiler,publishWorkspaceTestPin,testInvocation} from './test-profile.ts';
import {createTestScratchRoot,verifyTestScratchRoot} from './test-scratch.ts';
import {registerCommandCloser} from '../differential/command-entry/main.ts';
const env=process.env,run=env.NTS_GATE_RUN_DIR,step=env.NTS_GATE_STEP,mode=${JSON.stringify(mode)};
assert.equal(env.NTS_BIN,undefined,'the warm path cannot be handed to Cargo or replay');
const scratch=createTestScratchRoot(env.TMPDIR,'nts-tests-');
durableRecord(join(run,'fixture-scratch.json'),scratch.receipt);
registerCommandCloser('scratch gate/tests.mjs',{close:()=>{
  verifyTestScratchRoot(scratch.receipt);
  rmSync(scratch.path,{recursive:true,force:true});
}});
const invocation=testInvocation('workspace',[],env),compiler=join(invocation.profileDirectory,'nts');
const fresh=${JSON.stringify(freshCompiler)};
writeFileSync(compiler,fresh);
const artifact=join(scratch.path,'artifacts.json');
durableRecord(artifact,{version:2,status:0,buildFinished:true,workspaceCompiler:{path:compiler,sha256:createHash('sha256').update(fresh).digest('hex')}});
const pin=pinWorkspaceTestCompiler(invocation,artifact);
registerCommandCloser('workspace test compiler pin',{close:()=>pin.release()});
if(mode!=='missing')publishWorkspaceTestPin(run,step,invocation,pin);
const replacement='#!/bin/sh\\nprintf replacement\\n';
writeFileSync(compiler,replacement);
const replay=spawnSync(pin.paths.nts,[],{encoding:'utf8'});
assert.equal(replay.status,0,replay.stderr);
assert.equal(replay.stdout,'fresh\\n');
if(mode==='inconsistent'){
  const receipt=join(run,step+'.workspace-compiler.json'),row=JSON.parse(readFileSync(receipt,'utf8'));
  const replacementDigest=createHash('sha256').update(replacement).digest('hex');
  row.identity.sha256=replacementDigest;
  row.identity.bundle.members.nts=replacementDigest;
  durableRecord(receipt,row);
}
`,true);
  if(mode==='published'){
    assert.ok(planned);
    assert.equal(actual.status,0,actual.stdout+actual.stderr);
    assert.equal(step('tests').verdict,'PASS');
    const identity=summary.identities.nts,hash=createHash('sha256').update(freshCompiler).digest('hex');
    assert.equal(identity.sha256,hash);
    assert.equal(identity.bundle.members.nts,hash);
    assert.equal(identity.path,join(planned.env.CARGO_TARGET_DIR!,'nts-dev','nts'));
    const scratch=JSON.parse(readFileSync(join(directory,'fixture-scratch.json'),'utf8'));
    assert.equal(existsSync(scratch.path),false,'the tests step disposes of its scratch');
    assert.equal(readFileSync(identity.pinned,'utf8'),freshCompiler);
    assert.equal(identity.pinned,join(planned.env.XDG_CACHE_HOME!,'nts-gate','bin-v2',identity.bundle.sha256,'nts'));
    assert.notEqual(readFileSync(identity.path,'utf8'),freshCompiler);
  }else{
    assert.equal(actual.status,1,actual.stdout+actual.stderr);
    assert.equal(step('tests').verdict,'INSTRUMENT');
    assert.match(step('tests').reason,/workspace test compiler receipt for tests/);
    if(mode==='inconsistent')assert.match(step('tests').reason,/bundle digest disagrees with its members/);
    assert.equal(summary.identities.nts.sha256,null,'the target replacement is not evidence');
  }
});

test('a run of only treeOnly steps captures no oracle dependencies, and an oracle entry in one fails by its name',t=>{
  const {actual,directory,step,sealed}=runnerFixture(t,'tree-only-runner','rustfmt records',observe);
  assert.equal(actual.status,1,actual.stdout+actual.stderr);
  assert.equal(sealed,false,'no requested step uses the oracle, so the run seals nothing');
  assert.match(actual.stdout,/oracle: not captured; every requested step is treeOnly/);
  const observed=JSON.parse(readFileSync(join(directory,'observed-rustfmt.json'),'utf8'));
  assert.deepEqual(observed,{dependencies:null,declined:'rustfmt'});
  assert.equal(step('rustfmt').verdict,'PASS');
  assert.equal(step('records').verdict,'FAIL','the undeclared oracle use is red');
  assert.match(readFileSync(step('records').log,'utf8'),undeclared);
});

test('a run with a step that may use the oracle seals it, and still refuses a treeOnly step\'s oracle entry by name',t=>{
  const {actual,directory,step,sealed,planned}=runnerFixture(t,'oracle-runner','services-smoke records',observe);
  assert.ok(planned);
  assert.equal(actual.status,1,actual.stdout+actual.stderr);
  assert.equal(sealed,true,'services-smoke is not treeOnly, so the run seals');
  assert.doesNotMatch(actual.stdout,/oracle: not captured/);
  const observed=JSON.parse(readFileSync(join(directory,'observed-services-smoke.json'),'utf8'));
  assert.equal(observed.declined,null);
  assert.equal(JSON.parse(observed.dependencies).ownerStep,'services-smoke');
  assert.equal(JSON.parse(observed.dependencies).directory,join(planned.temporary.path,'oracle-dependencies'));
  assert.equal(step('services-smoke').verdict,'PASS');
  assert.equal(step('records').verdict,'FAIL');
  assert.match(readFileSync(step('records').log,'utf8'),undeclared);
});

test('a runner reports its owned environment, diagnostics, capture costs and cleanup',t=>{
  const {actual,directory,planned,summary}=runnerFixture(t,'canonical-runner','services-smoke react-sources native-counts on-device',`import fs from 'node:fs';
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
if(env.NTS_GATE_STEP==='services-smoke'){
  durableRecord(env.NTS_GATE_RUN_DIR+'/observed.json',env);
  for(const [nodeVersion,wallMs,peakBytes] of [['26.0.0',1234.5,1048576],['26.1.0',2345.5,2097152]]){
    const directory=cap.directory+'/node-'+nodeVersion;
    const owner={version:1,step:'services-smoke',nodeVersion,project:process.cwd(),directory,mode:'emit',inputsSha256:'a'.repeat(64)};
    fs.appendFileSync(cap.directory+'/oracle-owner-calls.jsonl',JSON.stringify(owner)+'\\n');
    fs.mkdirSync(directory,{recursive:true});
    durableRecord(directory+'/ready.json',{version:1,inputSet:{identity:{node:nodeVersion}},sourceRevision:cap.sourceRevision,
      lockfileSha256:cap.lockfileSha256,ownerStep:'services-smoke',cost:{wallMs,peakBytes}});
    for(const mode of ['cold','hit','hit'])
      fs.appendFileSync(env.NTS_GATE_RUN_DIR+'/oracle-dependency-calls.jsonl',JSON.stringify({version:1,step:'services-smoke',nodeVersion,
        directory,mode,pnpmSelectionCommands:0,wallMs:mode==='cold'?wallMs:1})+'\\n');
  }
}
`);
  assert.ok(planned);
  assert.equal(actual.status,0,actual.stdout+actual.stderr);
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
    const owner=summary.steps.find((row:{name:string})=>row.name==="services-smoke");
    assert.equal(owner.oracle_capture.ownerStep,"services-smoke");
    assert.equal(owner.oracle_capture.images.length,2,"both owned runtime images must be recovered");
    assert.deepEqual(owner.oracle_capture.images.find((image:{nodeVersion:string})=>image.nodeVersion==="26.0.0").cost,{wallMs:1234.5,peakBytes:1048576});
    assert.deepEqual(owner.oracle_capture.images.find((image:{nodeVersion:string})=>image.nodeVersion==="26.1.0").cost,{wallMs:2345.5,peakBytes:2097152});
    assert.equal(owner.oracle_capture.calls.cold,2);assert.equal(owner.oracle_capture.calls.hits,4);
    assert.equal(summary.steps.filter((row:{oracle_capture?:unknown})=>row.oracle_capture).length,1,"the cached user's step does not own the build cost");
    const cached=summary.steps.find((row:{name:string})=>row.name==="react-sources");
    assert.doesNotMatch(readFileSync(cached.log,"utf8"),/oracle dependency capture:/);
    const log=readFileSync(owner.log,"utf8");
    assert.equal(log.split("\n").filter(line=>line.startsWith("oracle dependency capture: ")).length,2,"each swallowed child cost reaches its owning step log exactly once");
    assert.match(log,/"wallMs":1234.5,"peakBytes":1048576/);
  assert.equal(observed.LANG,"C.UTF-8");assert.equal(observed.NODE_OPTIONS,undefined);assert.equal(observed.PRIVATE_TOKEN,undefined);assert.equal(observed.TMPDIR,join(directory,"tmp"));
  assert.doesNotMatch(actual.stdout,/PRIVATE_TOKEN=hidden|NODE_OPTIONS=--max-old-space-size=8192/);
});


