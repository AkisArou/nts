import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {existsSync,mkdtempSync,readFileSync} from 'node:fs';
import {dirname,join,resolve} from 'node:path';
import {tmpdir} from 'node:os';
import {fileURLToPath,pathToFileURL} from 'node:url';
import {test,type TestContext} from 'node:test';
import {prepareChildObserver,observedSpawnSync,type ChildUsage} from '../gate/child-rusage.ts';
import {fileInput} from '../gate/reader-inputs/main.ts';
import {fixtureEnvironment,testEnvironment,testEnvironmentHandoff} from '../gate/test-environment.ts';
import {testScratch} from '../gate/test-scratch.ts';
import {observePinnedPrograms} from './oracle-program-observations.ts';
import programObservations from './oracle-program-observations.json' with {type:'json'};

import * as oracleOwner from "./oracle-emit.ts";
import {OracleWorker,oracleLoaderReady,oracleRuntimeFile} from './oracle-emit.ts';
import {boundedCompiler,diagnostics,execute,oracleExecution,prepare,prepareOracle,toolchain,workspace} from './oracle-emit-fixture.ts';
import {REPOSITORY} from './oracle-services.ts';
import {removeOracleSnapshot} from './oracle-snapshot.ts';
import {OUTCOME_ORACLE_PRELOADS,outcomeSourceAssets} from '../conformance/outcomes-project.ts';

async function checkSourceOwnedHostProject(t:TestContext){
  const output=mkdtempSync(join(tmpdir(),'nts-oracle-host-context-'));
  t.after(()=>removeOracleSnapshot(output));
  const project=join(REPOSITORY,'tooling/conformance/tsconfig.json'),entry=join(REPOSITORY,'tooling/conformance/node-preloads.ts');
  const worker=new OracleWorker(join(output,'worker'),toolchain);
  try{
    const cwd=dirname(project),reference=await boundedCompiler(worker.compiler,['--project',project,'--noEmit','--tsBuildInfoFile',join(output,'reference.tsbuildinfo'),'--pretty','false'],cwd);
    let result:Awaited<ReturnType<typeof boundedCompiler>>|undefined;
    const [prepared]=await worker.prepareBatch([{entry,project,directory:join(output,'emit')}],async(...args)=>result=await boundedCompiler(...args));
    assert.ok(result);assert.equal(reference.status,0,reference.stdout+reference.stderr);assert.equal(result.status,0,result.stdout+result.stderr);
    assert.equal(JSON.parse(result.stdout).diagnostics,reference.stdout+reference.stderr);
    assert.deepEqual(diagnostics(result.stdout+result.stderr,cwd),diagnostics(reference.stdout+reference.stderr,cwd));
    const stored=JSON.parse(readFileSync(prepared.manifest,'utf8'));
    assert.equal(stored.groups[0].project,project);assert.ok(stored.inputs[project]);assert.ok(stored.sources[entry]);
  }finally{worker.close();}
}

async function checkActualOutcomePreloads(t:TestContext){
  const root=workspace(t,{'src/main.ts':"throw new RangeError('owner control');\n"});
  const prepared=oracleExecution((await prepare(root,'src/main.ts',{preloads:[...OUTCOME_ORACLE_PRELOADS],sourceAssets:outcomeSourceAssets()})));
  const stored=JSON.parse(readFileSync(prepared.manifest,'utf8'));
  for(const entry of OUTCOME_ORACLE_PRELOADS)assert.ok(stored.sources[entry],'ordinary host project owns the actual consumer preload');
  const run=spawnSync(process.execPath,[...prepared.args,...OUTCOME_ORACLE_PRELOADS.flatMap(file=>['--import',file]),join(root,'src/main.ts')],{encoding:'utf8',cwd:root,env:{...fixtureEnvironment(t),...prepared.env}});
  assert.equal(run.status,1);assert.equal(run.stdout,'');assert.equal(run.stderr,'nts: uncaught RangeError: owner control\n');
  assert.deepEqual(oracleLoaderReady(prepared),{ready:true});
}

async function checkConfiguredWebHost(t:TestContext){
  const root=workspace(t,{'src/main.ts':'console.log(19);\n'},{types:[]});
  const project=join(REPOSITORY,'runtime/web-platform/host/tsconfig.json'),entry=join(dirname(project),'node-runtime.ts');
  const original=JSON.parse(readFileSync(project,'utf8'));
  assert.equal(original.compilerOptions.rootDir,'..');
  const prepared=(await prepare(root,'src/main.ts',{preloads:[{entry,project}]}));
  const stored=JSON.parse(readFileSync(prepared.manifest,'utf8')),host=stored.groups.find((group:oracleOwner.EmitGroup)=>group.project===project);
  assert.ok(host);assert.equal(host.options.rootDir,join(REPOSITORY,'runtime/web-platform'));
  assert.ok(stored.groups.some((group:oracleOwner.EmitGroup)=>group.project===join(REPOSITORY,'runtime/ecmascript/tsconfig.json')));
  const run=execute(root,prepared);assert.equal(run.status,0,run.stderr);assert.equal(run.stdout,'19\n');
  assert.deepEqual(oracleLoaderReady(prepared),{ready:true});
}

async function checkChildExitStatus(t:TestContext){
  const root=workspace(t,{
    'tooling/driver.mjs':`import {spawnSync} from 'node:child_process';
import {createRequire} from 'node:module';
import {pathToFileURL} from 'node:url';
const api=await import(new URL('./assets/oracle-loader.ts',pathToFileURL(process.env.NTS_ORACLE_EMIT_MANIFEST)));
const handle=api.oracleHarnessCapability();
const source=process.argv[2];
if(process.argv[3]==='child'){
  handle.commonJS(source);
  createRequire(source)(source);
}else{
  for(const code of [1,2,0]){
    const env=handle.child(source,source);
    const result=spawnSync(process.execPath,[...process.execArgv,process.argv[1],source,'child',String(code)],{encoding:'utf8',env:{...${testEnvironmentHandoff()},...env}});
    if(result.status!==code)throw Error(JSON.stringify({code,status:result.status,signal:result.signal,stderr:result.stderr,error:result.error?.message}));
    console.log(result.status);
  }
}
`,
    'case.cjs':"process.exit(Number(process.argv.at(-1)));\n",
  });
  const entry=join(root,'tooling/driver.mjs'),source=join(root,'case.cjs'),prepared=(await prepareOracle({entry,project:null,runtimeRoots:[root],toolchain,directory:join(root,'prepared')})),driver=oracleRuntimeFile(prepared,entry),execution=oracleExecution(prepared,driver,[source]);
  const actual=spawnSync(process.execPath,[...execution.args,driver,source],{cwd:root,encoding:'utf8',env:{...fixtureEnvironment(t),...execution.env}});
  assert.equal(actual.status,0,actual.stderr);assert.equal(actual.stdout,'1\n2\n0\n');
  const rows=readFileSync(execution.loaderState,'utf8').trim().split('\n').map(line=>JSON.parse(line) as {status:string;execution?:string});
  const starts=rows.filter(row=>row.status==='child-start').map(row=>row.execution),ready=rows.filter(row=>row.status==='child-ready').map(row=>row.execution);
  assert.equal(starts.length,3);assert.equal(new Set(starts).size,3);assert.deepEqual(ready,starts);assert.deepEqual(oracleLoaderReady(execution),{ready:true});
}

test('the owned oracle runner prepares, accounts for and hands off a real dependency image',async t=>{
  {
    const own=testScratch(t,'producer-direct-entry-refusal'),gate=fileInput(new URL('../gate/all.sh',import.meta.url)),before=readFileSync(gate);
    const result=spawnSync(process.execPath,[fileURLToPath(new URL('./oracle-reservation-fixture.ts',import.meta.url)),'--owned-producer',own],
      {env:testEnvironment(),encoding:'utf8'});
    assert.notEqual(result.status,0);assert.match(result.stderr,/producer fixture source must be its acquired staged tree/);
    assert.deepEqual(readFileSync(gate),before);assert.equal(existsSync(join(own,'home')),false);
  }
  {
    const own=testScratch(t,'producer-fixture-accounting'),env=testEnvironment(),prepared=prepareChildObserver(own,env);assert.ok(prepared.observer,prepared.error??'the fixture observer compiled');
    let usage:ChildUsage|undefined;
    const result=observedSpawnSync(process.execPath,[fileURLToPath(new URL('./oracle-reservation-fixture.ts',import.meta.url))],
      {env,encoding:'utf8',maxBuffer:16*2**20},prepared.observer,value=>{usage=value;});
    t.diagnostic(JSON.stringify({kind:'producer-fixture-cost',basis:'wait4 of the complete fixture and waited descendants',usage}));
    assert.ok(usage,'the real fixture retains waited wall and CPU');
    assert.equal(result.status,0,result.stdout+result.stderr);assert.equal(result.signal,null);
    const rows=result.stdout.trim().split('\n').map(line=>JSON.parse(line) as {counts?:number[];modes?:string[];step?:string;zeroMemoryConsumed?:boolean;registeredImageDropped?:boolean;producerSource:string});
    assert.ok(rows.some(row=>JSON.stringify(row.counts)==='[1,2,2]'&&JSON.stringify(row.modes)==='["cold","hit"]'));
    assert.ok(rows.some(row=>row.step==='PASS'&&row.zeroMemoryConsumed===true));
    assert.ok(rows.some(row=>row.registeredImageDropped===true));
    assert.ok(rows.every(row=>row.producerSource!==resolve(fileURLToPath(new URL('../..',import.meta.url)))),'the installer executes from its fixture source');
  }
  await checkSourceOwnedHostProject(t);
  await checkActualOutcomePreloads(t);
  await checkConfiguredWebHost(t);
  await checkChildExitStatus(t);
  assert.deepEqual(observePinnedPrograms(),programObservations,'oracle Program observations changed. Regenerate with oracle-program-observations.ts --record.');
});
