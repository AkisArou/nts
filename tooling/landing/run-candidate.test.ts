// A landing's candidate (run.ts): its pinned Node, the build and gate
// environment it creates with its own producer, and the oracle handoff it
// inherits or holds. Shared helpers are in run-fixture.ts.
import {test} from "node:test";
import {fixtureEnvironment} from "../gate/test-environment.ts";
import assert from "node:assert/strict";
import {spawnSync} from "node:child_process";
import {chmodSync,copyFileSync,existsSync,mkdirSync,readFileSync,unlinkSync,writeFileSync,symlinkSync,readdirSync} from "node:fs";
import {createHash} from "node:crypto";
import {join,dirname} from "node:path";
import {gateEnvironment,sealOracleRun} from '../gate/canonical-environment.ts';
import {hostEnvironment} from '../gate/host-environment.ts';
import {ENVIRONMENT_CONTEXT} from '../differential/oracle-seal/main.ts';
import {launcherEnvironment,PROFILE,runLanding} from "./run.ts";
import {nodeInstallation} from "../gate/toolchain-fixture.ts";
import {fullEnvironment} from "../census/full-plan.ts";
import {candidateCommand,candidateCommandAsync} from "./candidate-environment.ts";
import {GATE,fixture} from './run-fixture.ts';
import {clippyTarget} from "../gate/build-targets.ts";
import {ownMemory} from '../gate/test-memory.ts';
import {hostObservations} from '../gate/host-observations.ts';
import {finishRunTemporary} from '../gate/run-temporary.ts';
import {treeProcessFixture} from './tree-users-fixture.ts';
import {durableRecord} from '../gate/durable-record.ts';
import {generatedJavaScript} from '../gate/generated-javascript.ts';
import {pathToFileURL} from 'node:url';

function downlevelFactory(file:string,entered?:string){
 const source=readFileSync(file,'utf8'),anchor='export function gateEnvironment(';
 assert.equal(source.split(anchor).length,2);unlinkSync(file);
 writeFileSync(file,source.replace(anchor,'function heldGateEnvironment(')+generatedJavaScript(`
import {writeFileSync as mark797Factory} from 'node:fs';
export function gateEnvironment(...args){
 ${entered?`mark797Factory(${JSON.stringify(entered)},'entered');`:''}
 const planned=heldGateEnvironment(...args),{observations,...legacy}=planned;
 return legacy;
}
`));
}

test('a downlevel candidate closes a red image with its owned view instead of the ambient empty view',async t=>{
 for(const held of [true,false])await t.test(held?'owned holder keeps the image':'owned empty view permits disposal',async t=>{
 const f=fixture(t,{coldInstall:false}),options=f.options([]),processes=treeProcessFixture(t),image=join(f.run,'tmp/compat-image/tree');
 if(held)symlinkSync(image,join(processes.task,'fd/3'));
 const memory=ownMemory(join(f.own,'supplied-view'),{processUsers:{kind:'proc',root:processes.proc}}),ambient=ownMemory(join(f.own,'ambient-view'));
 downlevelFactory(join(f.tree,'tooling/gate/canonical-environment.ts'));
 const receipt=join(f.controls,'red-image.json'),command=join(f.controls,'red-image.mjs');
 writeFileSync(command,generatedJavaScript(`
import {mkdirSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {createRunOracleImage,finishRunTemporary} from ${JSON.stringify(pathToFileURL(join(f.tree,'tooling/gate/run-temporary.ts')).href)};
import {hostObservations} from ${JSON.stringify(pathToFileURL(join(f.tree,'tooling/gate/host-observations.ts')).href)};
import {durableRecord} from ${JSON.stringify(pathToFileURL(join(f.tree,'tooling/gate/durable-record.ts')).href)};
const owned=JSON.parse(process.env.NTS_GATE_ENV_CONTEXT).temporary,parent=join(owned.path,'compat-image');mkdirSync(parent);
const tree=createRunOracleImage(owned,process.env.HOME,join(parent,'tree'));writeFileSync(join(tree,'payload'),'identity bytes');
const result=finishRunTemporary(owned,process.env.HOME,false,{host:hostObservations(process.env)});
durableRecord(${JSON.stringify(receipt)},{owned,result});process.exitCode=1;
`));
 let owned:import('../gate/run-temporary.ts').RunTemporary|undefined;
 try{
  const result=await candidateCommandAsync(process.execPath,{tree:f.tree,run:f.run,owned:{...options.owned,...memory},command:[process.execPath,command],discardTemporary:true},
   {...launcherEnvironment(options.env),...ambient});
  assert.equal(result.status,held?2:1,(result.stdout??'')+(result.stderr??''));assert.equal(result.signal,null);
  if(held)assert.match(result.error!.message,/process 42 owns fd/);else assert.equal(result.error,undefined);
  const closed=JSON.parse(readFileSync(receipt,'utf8'));owned=closed.owned;
  assert.equal(closed.result.state,'retained after red',JSON.stringify(closed.result));
  const directory=join(options.env!.HOME!,'.cache/nts-gate/closed-temporaries'),rows=readdirSync(directory).filter(name=>name.endsWith('.json'));
  if(held){
   assert.deepEqual(closed.result.oracle_images,[{path:image,bytes:null,state:'kept: process 42 owns fd/3 in '+image}]);
   assert.equal(readFileSync(join(image,'payload'),'utf8'),'identity bytes','the wrapper did not discard through its empty ambient view');
   assert.equal(rows.length,1);const registered=JSON.parse(readFileSync(join(directory,rows[0]!),'utf8'));
   assert.deepEqual(registered.oracle_images,closed.result.oracle_images);assert.equal(registered.owned.path,owned!.path);
  }else{
   assert.equal(closed.result.oracle_images.length,1);assert.equal(closed.result.oracle_images[0].state,'dropped');assert.ok(closed.result.oracle_images[0].bytes>0);
   assert.equal(existsSync(image),false);assert.equal(existsSync(owned!.path),false);assert.deepEqual(rows,[]);
  }
 }finally{
  if(held)unlinkSync(join(processes.task,'fd/3'));
  if(owned&&existsSync(owned.path))assert.equal(finishRunTemporary(owned,options.env!.HOME!,true,{host:hostObservations(memory)}).state,'removed after green');
 }
 });
});

test('the candidate launcher validates its owned view before a downlevel factory can allocate',async t=>{
 const f=fixture(t,{coldInstall:false}),options=f.options([]),entered=join(f.controls,'factory-entered'),file=join(f.tree,'tooling/gate/canonical-environment.ts');
 downlevelFactory(file,entered);
 // Keep the generated factory synchronous, with an observable entry before the
 // real factory's own validation. Only the launcher's precondition can prevent it.
 const descriptor=JSON.parse(readFileSync(f.memory.NTS_HOST_OBSERVATIONS,'utf8'));delete descriptor.processUsers;durableRecord(f.memory.NTS_HOST_OBSERVATIONS,descriptor);
 const result=await candidateCommandAsync(process.execPath,{tree:f.tree,run:f.run,owned:options.owned!,command:['/must-not-start']},launcherEnvironment(options.env));
 assert.equal(result.status,2);assert.match(result.error!.message,/host observation processUsers is missing or invalid/);
 assert.equal(existsSync(entered),false);assert.equal(existsSync(join(f.run,'tmp')),false);
 assert.equal(existsSync(join(f.run,'tmp/compat-image/tree')),false);
 assert.deepEqual(readdirSync(f.run),['candidate-groups'],'only the launcher receipt namespace was allocated');
 assert.deepEqual(readdirSync(join(f.run,'candidate-groups')),[],'the actual group receipt was removed after joined refusal');
});

test('a candidate that rewrites its owned observation descriptor refuses before the payload',async t=>{
 const f=fixture(t,{coldInstall:false}),options=f.options([]),file=join(f.tree,'tooling/gate/canonical-environment.ts'),other=ownMemory(join(f.own,'rewritten-view'));
 const source=readFileSync(file,'utf8'),anchor='return { env, report, temporary, observations };';assert.equal(source.split(anchor).length,2);unlinkSync(file);
 writeFileSync(file,source.replace(anchor,`env.NTS_HOST_OBSERVATIONS=${JSON.stringify(other.NTS_HOST_OBSERVATIONS)};${anchor}`));
 const result=await candidateCommandAsync(process.execPath,{tree:f.tree,run:f.run,owned:options.owned!,command:['/must-not-start'],discardTemporary:true},launcherEnvironment(options.env));
 assert.equal(result.status,2);assert.match(result.error!.message,/candidate environment changed the owned host observation descriptor: NTS_HOST_OBSERVATIONS/);
 assert.equal(existsSync(join(f.run,'tmp')),false,'the launcher still closes the allocated empty root through its held view');
});

test("a runner's in-process provisioning ignores a launcher-supplied Git", t => {
  const f = fixture(t), options = f.options([]), bin = join(f.own, "launcher-tools");
  mkdirSync(bin);
  writeFileSync(join(bin, "git"), "#!/bin/sh\nprintf launcher-git\n", { mode: 0o755 });
  mkdirSync(join(f.target, PROFILE), { recursive: true });
  writeFileSync(join(f.target, PROFILE, "nts"), "#!/bin/sh\n", { mode: 0o755 });
  f.control("rustfmt", "pass");
  const planned = gateEnvironment(launcherEnvironment(options.env), {
    run: f.run, oracleRoot: f.tree, oracleAdmissionContext: "gate",
    owned: { ...options.owned, NTS_BIN: join(f.target, PROFILE, "nts"), CARGO_TARGET_DIR: f.target },
  });
  const result = spawnSync(process.execPath, [join(f.tree, "tooling/gate/run.mjs"), "rustfmt"], {
    cwd: f.tree, env: { ...planned.env, PATH: bin + ":" + planned.env.PATH }, encoding: "utf8",
  });
  assert.equal(result.status, 0, result.stdout + result.stderr);
  const summary = JSON.parse(readFileSync(join(f.run, "summary.json"), "utf8"));
  assert.equal(summary.environment.canonical, true);
  assert.equal(summary.identities.commit, options.commit);
  assert.equal(summary.steps[0].verdict, "PASS");
});

test("a landing launches the candidate's pinned Node and forwards it to the build and child commands",async t=>{
  const f=fixture(t),pin="99.1.0",installations=join(f.own,"installed"),log=join(f.own,"node-launches.jsonl");
  const node=nodeInstallation(installations,pin,log);
  writeFileSync(join(f.tree,".tool-versions"),`nodejs ${pin}\n`);
  const ran=await runLanding(f.options(["build","rustfmt"],{nodeInstallations:installations,
    build:["sh","-c",`node --version > "$CARGO_TARGET_DIR/build-node"; mkdir -p "$CARGO_TARGET_DIR/${PROFILE}"; printf '#!/bin/sh\\n' > "$NTS_BIN"; chmod +x "$NTS_BIN"`]}));
  assert.equal(ran.state,"green",ran.message);
  assert.equal(readFileSync(join(f.target,"build-node"),"utf8"),"v"+pin+"\n");
  const calls=readFileSync(log,"utf8").trim().split("\n").map(line=>JSON.parse(line) as string[]);
  assert.ok(calls.some(args=>args[0]===join(f.tree,"tooling/gate/run.mjs")),"the runner is launched through the selected absolute binary");
  const environment=JSON.parse(readFileSync(join(f.run,"summary.json"),"utf8")).environment;
  assert.equal(environment.host.PATH.split(":")[0],dirname(node));
});

test("missing and wrong-version candidate Node installations hold without a launcher fallback",async t=>{
  for(const present of [false,true])await t.test(present?"wrong version":"not installed",async()=>{
    const f=fixture(t,{coldInstall:false}),pin="99.1.0",installations=join(f.own,"installed");
    writeFileSync(join(f.tree,".tool-versions"),`nodejs ${pin}\n`);
    if(present)nodeInstallation(installations,pin,join(f.own,"node-launches.jsonl"),"98.0.0");
    const rustRecords=[{revision:'a'.repeat(40),decision:{record:'absent-live' as const,reason:'unverified-record: no accepted blob',blob:null}}];
    const ran=await runLanding(f.options(["rustfmt"],{nodeInstallations:installations,rustRecords}));
    assert.equal(ran.state,"held");assert.match(ran.message,/pinned Node 99\.1\.0/);
    assert.match(ran.message,/asdf install nodejs 99\.1\.0/);assert.deepEqual(f.calls(),[]);
    assert.deepEqual(JSON.parse(readFileSync(join(f.run,'landing.json'),'utf8')).rustRecords,rustRecords,'even a held run retains its structured selection decision');
  });
});

test("the candidate creates its build and gate environment with its own changed producer",async t=>{
  const f=fixture(t),canonical=join(f.tree,'tooling/gate/canonical-environment.ts'),producer=join(f.tree,'tooling/differential/oracle-dependencies.ts');
  for(const file of [canonical,producer]){const bytes=readFileSync(file);unlinkSync(file);writeFileSync(file,bytes);}
  copyFileSync(join(GATE,'../differential/oracle-toolchain.json'),join(f.tree,'tooling/differential/oracle-toolchain.json'));
  writeFileSync(producer,readFileSync(producer,'utf8')+'\n// This candidate owns a different provisioner.\n');
  const expected=createHash('sha256').update(readFileSync(producer)).digest('hex');
  const options=f.options(['build','rustfmt'],{build:[process.execPath,'--input-type=module','-e',`import {mkdirSync,writeFileSync} from 'node:fs';import {dirname} from 'node:path';writeFileSync(${JSON.stringify(join(f.controls,'build-capture'))},process.env.NTS_ORACLE_DEPENDENCIES);mkdirSync(dirname(process.env.NTS_BIN),{recursive:true});writeFileSync(process.env.NTS_BIN,'#!/bin/sh\\n',{mode:0o755});`]});
  // A controller-owned same-root grant cannot be verified by this producer.
  const wrongRun=f.run+'-wrong-producer';
  const wrong=gateEnvironment(launcherEnvironment(options.env),{run:wrongRun,owned:{...options.owned,NTS_GATE_STEPS:'rustfmt'},oracleRoot:f.tree});
  const before=spawnSync(process.execPath,[join(f.tree,'tooling/gate/run.mjs')],{cwd:f.tree,env:wrong.env,encoding:'utf8'});
  assert.notEqual(before.status,0);assert.match(before.stdout+before.stderr,/oracle dependency provisioner source mismatch/);
  assert.equal(JSON.parse(readFileSync(join(wrongRun,'summary.json'),'utf8')).steps[0].verdict,'INSTRUMENT');
  const ran=await runLanding(options);assert.equal(ran.state,'green',ran.message);
  assert.equal(JSON.parse(readFileSync(join(f.controls,'build-capture'),'utf8')).helperSha256,expected);
  const summary=JSON.parse(readFileSync(join(f.run,'summary.json'),'utf8'));
  assert.equal(JSON.parse(summary.environment.host.NTS_ORACLE_DEPENDENCIES).helperSha256,expected);
  assert.equal(summary.environment.canonical,true);
  // The full check's controller-root grant is foreign. The measured runner
  // already captures with its own producer after pinned.sh changes trees.
  const full=join(f.own,'home/.cache/full'),env=fullEnvironment({candidate:false,commit:options.commit,label:'MAIN',run:full,tree:f.tree,target:f.target},['rustfmt'],hostEnvironment(options.env!));
  const fullOwned=gateEnvironment(env,{run:full,owned:{...f.memory,...f.cache.owned}}).env;
  const measured=spawnSync(process.execPath,[join(f.tree,'tooling/gate/run.mjs')],{cwd:f.tree,env:fullOwned,encoding:'utf8'});
  assert.equal(measured.status,0,measured.stdout+measured.stderr);
  const observed=JSON.parse(readFileSync(join(full,'summary.json'),'utf8'));
  assert.equal(JSON.parse(observed.environment.host.NTS_ORACLE_DEPENDENCIES).helperSha256,expected);
  assert.equal(observed.environment.canonical,true);
});

test("a candidate missing the gateEnvironment contract is refused by name without executing its build",async t=>{
  const f=fixture(t,{coldInstall:false}),file=join(f.tree,'tooling/gate/canonical-environment.ts');unlinkSync(file);writeFileSync(file,'export const legacy=true;\n');
  const ran=await runLanding(f.options(['build'],{build:['sh','-c',`echo forbidden > ${JSON.stringify(join(f.controls,'built'))}`]}));
  assert.equal(ran.state,'red');assert.equal(existsSync(join(f.controls,'built')),false);
  assert.match(readFileSync(ran.steps[0]!.log!,'utf8'),/candidate environment contract: .*canonical-environment.ts must export gateEnvironment/);
});

test('an exception creating the candidate environment holds the landing instead of failing its build',async t=>{
  const f=fixture(t,{coldInstall:false}),file=join(f.tree,'tooling/gate/canonical-environment.ts');unlinkSync(file);
  writeFileSync(file,"export function gateEnvironment(){throw Error('candidate environment setup control');}\n");
  const ran=await runLanding(f.options(['build'],{build:['sh','-c',`echo forbidden > ${JSON.stringify(join(f.controls,'built'))}`],attempts:1}));
  assert.equal(ran.state,'held');assert.equal(ran.steps[0]!.verdict,'INSTRUMENT');
  assert.match(ran.steps[0]!.reason!,/candidate environment setup control/);
  assert.equal(existsSync(join(f.controls,'built')),false);
});

test("the candidate environment launcher preserves killed and unstarted build observations",async t=>{
  for(const command of [['sh','-c','kill -TERM $$'],['/no-such-nts-build-command']]){
    const f=fixture(t,{coldInstall:false}),options=f.options([]),result=await candidateCommandAsync(process.execPath,{tree:f.tree,run:f.run,owned:options.owned!,command},launcherEnvironment(options.env));
    if(command[0]==='sh')assert.equal(result.signal,'SIGTERM');
    else assert.match(result.error!.message,/ENOENT/);
  }
});

test("a candidate gate rebinds an equal-input foreign oracle image but holds its own changed seal",async t=>{
  for(const foreign of [true,false])await t.test(foreign?"foreign root reuses the image under its own seal":"same-root corruption holds",async()=>{
    const f=fixture(t),parentWorkspace=foreign?fixture(t):f,options=f.options(["rustfmt"]);f.control("rustfmt","oracle-context");
    const launcher=launcherEnvironment(options.env);
    const planned=gateEnvironment(launcher,{run:f.run,owned:{...options.owned,...parentWorkspace.cache.owned,NTS_GATE_STEPS:"rustfmt"},
      oracleAdmissionContext:"gate",oracleRoot:parentWorkspace.tree});
    const parent=await sealOracleRun(planned),before=JSON.parse(parent.env.NTS_ORACLE_DEPENDENCIES!) as {source:string;sourceRevision:string;directory:string;admission:unknown;seal:{version:number;source:string;sourceRevision:string;record:string}};
    assert.equal(before.source,parentWorkspace.tree);
    const original=readFileSync(before.seal.record);
    writeFileSync(join(f.controls,"parent-record"),before.seal.record);
    if(!foreign){chmodSync(before.seal.record,0o644);writeFileSync(before.seal.record,Buffer.concat([original,Buffer.from(" ")]));chmodSync(before.seal.record,0o444);}
    const child=await candidateCommandAsync(process.execPath,{tree:f.tree,run:f.run,owned:f.cache.owned,command:[process.execPath,join(f.tree,"tooling/gate/run.mjs")]},parent.env);
    if(foreign){
      assert.equal(child.status,0,(child.stdout??'')+(child.stderr??''));
      const observed=JSON.parse(readFileSync(join(f.controls,"oracle-context.json"),"utf8")) as {capture:typeof before;imageSource:string;parentSha256:string;temporary:unknown};
      const after=observed.capture;
      assert.equal(after.source,f.tree);assert.equal(after.directory,before.directory);assert.equal(after.seal.record,before.seal.record);
      assert.equal(after.seal.version,2);assert.equal(after.seal.source,f.tree);assert.equal(after.seal.sourceRevision,after.sourceRevision);
      assert.deepEqual(after.admission,before.admission);
      assert.equal(observed.parentSha256,createHash("sha256").update(original).digest("hex"),"the unused parent capture remains intact until cleanup");
      assert.equal(observed.imageSource,before.source,'the immutable image retains its producer source');assert.deepEqual(observed.temporary,parent.temporary);
    }else{
      assert.notEqual(child.status,0,(child.stdout??'')+(child.stderr??''));
      assert.match((child.stdout??'')+(child.stderr??''),/oracle dependency.*(?:changed|identity|seal)/);
      assert.equal(existsSync(join(f.controls,"oracle-context.json")),false,"a corrupt owned seal grants no execution");
      assert.deepEqual(readFileSync(before.seal.record),Buffer.concat([original,Buffer.from(" ")]),"no replacement hides the corruption");
    }
  });
});

test('the candidate launcher refuses a malformed inherited oracle grant before executing a command',async t=>{
  const f=fixture(t,{coldInstall:false}),options=f.options(['rustfmt']),planned=gateEnvironment(options.env!,{run:f.run,owned:options.owned,oracleRoot:f.tree});
  const context=JSON.parse(planned.env[ENVIRONMENT_CONTEXT]!),cap=JSON.parse(planned.env.NTS_ORACLE_DEPENDENCIES!);cap.version=0;
  const raw=JSON.stringify(cap);context.owned.NTS_ORACLE_DEPENDENCIES=raw;context.report.host.NTS_ORACLE_DEPENDENCIES=raw;
  const child=await candidateCommandAsync(process.execPath,{tree:f.tree,run:f.run,owned:{},command:['sh','-c',`echo forbidden > ${JSON.stringify(join(f.controls,'launched'))}`]},
    {...planned.env,NTS_ORACLE_DEPENDENCIES:raw,[ENVIRONMENT_CONTEXT]:JSON.stringify(context)});
  assert.equal(child.status,2);assert.ok(child.stderr!==null);assert.match(child.stderr,/invalid owned oracle dependency handoff/);
  assert.match(child.error!.message,/invalid owned oracle dependency handoff/);
  assert.equal(existsSync(join(f.controls,'launched')),false);
});


test("the real gate runner selects the declared Clippy cache",async t=>{
  const f=fixture(t);f.control("clippy","target-dir");
  const ran=await runLanding(f.options(["build","clippy"]));
  assert.equal(ran.state,"green",ran.message);
  assert.equal(readFileSync(join(f.controls,"target-dir"),"utf8"),clippyTarget(f.target));
  assert.equal(existsSync(join(f.target,"debug")),false);
});


test('synchronous transaction and asynchronous candidate launchers share output and child receipts',async t=>{
 const f=fixture(t,{coldInstall:false}),options=f.options([]),request={tree:f.tree,run:f.run,owned:options.owned!,command:[process.execPath,'-e',"process.stdout.write('out');process.stderr.write('err');process.exitCode=7;"]};
 const sync=candidateCommand(process.execPath,request,launcherEnvironment(options.env));
 const asyncResult=await candidateCommandAsync(process.execPath,request,launcherEnvironment(options.env));
 const fields=(result:typeof asyncResult)=>({status:result.status,signal:result.signal,stdout:result.stdout,stderr:result.stderr,error:result.error?.message});
 assert.deepEqual(fields(asyncResult),fields(sync));assert.equal(asyncResult.status,7);assert.equal(asyncResult.stdout,'out');assert.equal(asyncResult.stderr,'err');
});


test('a candidate child leaves the parent available to join a real Worker',async t=>{
 const {Worker}=await import('node:worker_threads');
 const {workerLifecycle,newWorkerTerminal,workerDrainClock}=await import('../gate/worker-lifecycle.ts');
 const {waitFor}=await import('../gate/test-wait.ts');
 const f=fixture(t,{coldInstall:false}),options=f.options([]),ready=join(f.controls,'child-ready'),release=join(f.controls,'child-release'),workerFile=join(f.controls,'sampler.mjs'),terminal=newWorkerTerminal(),reports:string[]=[];
 writeFileSync(workerFile,`import {parentPort,workerData} from 'node:worker_threads';import {recordWorkerTerminal} from ${JSON.stringify(new URL('../gate/worker-lifecycle.ts',import.meta.url).href)};recordWorkerTerminal(new BigInt64Array(workerData.terminal),()=>71);parentPort.on('message',()=>{parentPort.postMessage({kind:'stopped',peak:0});parentPort.close();});`);
 const worker=new Worker(workerFile,{execArgv:[],env:fixtureEnvironment(t),workerData:{terminal:terminal.buffer}});
 const life=workerLifecycle(worker,'real candidate control',line=>reports.push(line),{...workerDrainClock({...options.env,...options.owned}),wallNow:()=>101},terminal);
 const command=[process.execPath,'--input-type=module','-e',`import {writeFileSync,existsSync,watch} from 'node:fs';const release=${JSON.stringify(release)};const closed=new Promise(resolve=>{const watcher=watch(${JSON.stringify(f.controls)},()=>{if(existsSync(release)){watcher.close();resolve();}});if(existsSync(release)){watcher.close();resolve();}});writeFileSync(${JSON.stringify(ready)},'ready');await closed;`];
 let returned=false;const pending=candidateCommandAsync(process.execPath,{tree:f.tree,run:f.run,owned:options.owned!,command},launcherEnvironment(options.env));pending.then(()=>{returned=true;},()=>{returned=true;});
 try{
  await waitFor('candidate child entry',()=>existsSync(ready),{stopped:()=>returned?'candidate exited before readiness':undefined});
  life.stop();await life.closed;assert.equal(returned,false,'child finished before parent Worker delivery control');
  assert.equal(Atomics.load(terminal,0),71n);assert.ok(reports.some(line=>line.includes('"workerTerminalHookAt":71')&&line.includes('"exitObservedAt":101')));
  writeFileSync(release,'release');const result=await pending;assert.equal(result.status,0,(result.stdout??'')+(result.stderr??''));
 }finally{writeFileSync(release,'release');await pending.catch(()=>{});life.stop();await life.closed.catch(()=>{});}
});
