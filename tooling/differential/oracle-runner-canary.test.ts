import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {cpSync,existsSync,mkdirSync,mkdtempSync,readFileSync,rmSync,symlinkSync,writeFileSync} from 'node:fs';
import {copyModuleClosure} from '../gate/module-closure-fixture.ts';
import {dirname,join,relative,resolve} from 'node:path';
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
import {OracleWorker,oracleLoaderReady,oracleRuntimeFile,type OraclePrepared,type OracleRuntimeDescriptor,type OracleRuntimeRoute,type ProgramEmission} from './oracle-emit.ts';
import {bare,boundedCompiler,changedSnapshot,diagnostics,execute,oracleExecution,ordinaryProject,prepare,prepareOracle,toolchain,workspace} from './oracle-emit-fixture.ts';
import {ORACLE_LOADER,oracleIdentity,REPOSITORY,verifyToolchain} from './oracle-services.ts';
import {ORACLE_EXECUTION_FILES,type HostObservation} from './oracle-runtime.ts';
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
    assert.equal(prepared.env.NODE_DISABLE_COMPILE_CACHE,'1','an oracle child writes no compile cache for modules only its case has');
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
async function checkRuntimeFilesystemIdentity(t:TestContext){
  const root=workspace(t,{
    'src/main.mjs':`import fs from 'node:fs';
import promises from 'node:fs/promises';
import {createRequire} from 'node:module';
const require=createRequire(import.meta.url),named=await import('node:fs');
console.log(fs.readFileSync===require('fs').readFileSync,fs.readFileSync===named.readFileSync);
console.log(fs.readFileSync(new URL('./data.txt',import.meta.url),'utf8'));
if(process.argv[2]){
  const path=new URL('./missing-'+process.argv[2],import.meta.url);
  try{
    const key=process.argv[2];
    if(key==='exists')console.log(fs.existsSync(path));
    else if(key==='read')fs.readFileSync(path);
    else if(key==='opendir')await promises.opendir(path);
    else if(key==='readdir')fs.readdirSync(path);
    else if(key==='stat')fs.statSync(path);
    else if(key==='access')await promises.access(path);
  }catch(error){console.log(error.code);}
}
`,
    'src/data.txt':'captured sibling',
  });
  const prepared=(await prepare(root,'src/main.mjs',{project:null,runtimeRoots:[join(root,'src/data.txt')]}));
  for(const key of ['exists','read','opendir','readdir','stat','access']){
    const own=oracleExecution(prepared);
    const run=spawnSync(process.execPath,[...own.args,join(root,'src/main.mjs'),key],{encoding:'utf8',env:{...fixtureEnvironment(t),...own.env}});
    assert.equal(run.status,0,run.stderr);assert.equal(run.stdout,`true true\ncaptured sibling\n${key==='exists'?'false':'ENOENT'}\n`);
    const health=oracleLoaderReady(own);assert.equal(health.ready,false);
    if(!health.ready)assert.match(health.why,/runtime asset was not captured: .*missing-/);
  }
  const healthy=oracleExecution(prepared),run=execute(root,healthy,'src/main.mjs');
  assert.equal(run.status,0,run.stderr);assert.equal(run.stdout,'true true\ncaptured sibling\n');
  assert.deepEqual(oracleLoaderReady(healthy),{ready:true});
}

async function checkLargeDriver(t:TestContext){
  const root=workspace(t,{
    'src/main.ts':"import {readFileSync} from 'node:fs'; console.log('program',this===undefined,readFileSync(0,'utf8')); export const value:number=19;\n",
  },{module:'nodenext',moduleResolution:'nodenext'});
  writeFileSync(join(root,'package.json'),'{"type":"commonjs"}');
  const owned=join(root,'owned');mkdirSync(owned);
  const prepared=(await prepare(root,'src/main.ts',{outputRoots:[owned]}));
  const stored=JSON.parse(readFileSync(prepared.manifest,'utf8'));
  const source=pathToFileURL(join(root,'src/main.ts')).href;
  const output=pathToFileURL(join(dirname(prepared.manifest),stored.sources[join(root,'src/main.ts')])).href;
  const body="console.log('driver',this===undefined); const value=await import("+JSON.stringify(source)+");console.log(value.value);\n//"+'padding'.repeat(45000)+'\n';
  assert.ok(Buffer.byteLength(body)>262144,'the complete driver exceeds Linux single-argument limits');
  const driver=join(owned,'driver.mjs'),plain=join(owned,'plain.mjs');
  writeFileSync(driver,body);writeFileSync(plain,body.replace(source,output));
  const reference=spawnSync(process.execPath,[plain],{cwd:root,env:fixtureEnvironment(t),input:'stdin payload',encoding:'utf8'});
  assert.equal(reference.status,0,reference.stderr);assert.equal(reference.stdout,'driver true\nprogram false stdin payload\n19\n');
  const run=(own:OraclePrepared)=>spawnSync(process.execPath,[...own.args,driver],{cwd:root,env:{...fixtureEnvironment(t),...own.env},input:'stdin payload',encoding:'utf8'});
  const absent=oracleExecution(prepared);run(absent);assert.equal(oracleLoaderReady(absent).ready,false);
  const healthy=oracleExecution(prepared,driver),actual=run(healthy);
  assert.equal(actual.status,0,actual.stderr);assert.equal(actual.stdout,reference.stdout);assert.deepEqual(oracleLoaderReady(healthy),{ready:true});
  const changed=oracleExecution(prepared,driver);writeFileSync(driver,body+'// changed\n');
  const rejected=run(changed),changedHealth=oracleLoaderReady(changed);
  assert.equal(rejected.stdout,'');assert.equal(changedHealth.ready,false);
  if(!changedHealth.ready)assert.match(changedHealth.why,/execution driver changed/);
  writeFileSync(driver,body);
  const mismatch=oracleExecution(prepared,driver),record=join(dirname(mismatch.loaderState),'module-inputs.json');
  const identity=JSON.parse(readFileSync(record,'utf8'));identity.manifestSha256='0'.repeat(64);writeFileSync(record,JSON.stringify(identity));
  const held=run(mismatch),heldHealth=oracleLoaderReady(mismatch);assert.equal(held.stdout,'');assert.equal(heldHealth.ready,false);
  if(!heldHealth.ready)assert.match(heldHealth.why,/execution module input identity mismatch/);
}

async function checkPromisifiedFilesystem(t:TestContext){
  const root=workspace(t,{
    'src/main.mjs':`import fs from 'node:fs';
import {promisify} from 'node:util';
import {createRequire} from 'node:module';
const require=createRequire(import.meta.url),named=await import('node:fs');
const exists=promisify(fs.exists),descriptor=Object.getOwnPropertyDescriptor(fs.exists,promisify.custom);
console.log(fs.exists===require('fs').exists,fs.exists===named.exists,exists===fs.exists[promisify.custom]);
console.log(descriptor?.writable,descriptor?.enumerable,descriptor?.configurable);
try{const result=await exists(new URL('./'+(process.argv[2]||'data.txt'),import.meta.url));console.log(typeof result,result);}catch(error){console.log('rejected',error);}
`,
    'src/data.txt':'captured sibling',
  });
  const prepared=(await prepare(root,'src/main.mjs',{project:null,runtimeRoots:[join(root,'src/data.txt')]}));
  const index=JSON.parse(readFileSync(join(dirname(prepared.manifest),'source-index.json'),'utf8'));
  const output=join(dirname(prepared.manifest),index.trees[0].root,root.slice(1),'src/main.mjs');
  for(const name of ['data.txt','missing.txt']){
    const reference=spawnSync(process.execPath,[output,name],{cwd:root,env:fixtureEnvironment(t),encoding:'utf8'});
    assert.equal(reference.status,0,reference.stderr);
    assert.equal(reference.stdout,`true true true\nfalse false false\nboolean ${name==='data.txt'}\n`);
    const own=oracleExecution(prepared);
    const run=spawnSync(process.execPath,[...own.args,join(root,'src/main.mjs'),name],{cwd:root,env:{...fixtureEnvironment(t),...own.env},encoding:'utf8'});
    assert.equal(run.status,reference.status,run.stderr);assert.equal(run.stdout,reference.stdout);
    const health=oracleLoaderReady(own);
    if(name==='data.txt')assert.deepEqual(health,{ready:true});
    else{assert.equal(health.ready,false);if(!health.ready)assert.match(health.why,/runtime asset was not captured: .*missing\.txt/);}
  }
  const following=oracleExecution(prepared);execute(root,following,'src/main.mjs');
  assert.deepEqual(oracleLoaderReady(following),{ready:true});
}

async function checkNearestPackageScope(t:TestContext){
  const root=workspace(t,{'src/deep/main.ts':'console.log(this===undefined);\n'});
  writeFileSync(join(root,'package.json'),'{"type":"commonjs"}');
  const extra={roots:[join(root,'src/deep/main.ts')]},prepared=(await prepare(root,'src/deep/main.ts',extra));
  const first=execute(root,prepared,'src/deep/main.ts');assert.equal(first.status,0,first.stderr);assert.equal(first.stdout,'false\n');
  const nearer=join(root,'src/deep/package.json'),manifest=JSON.parse(readFileSync(prepared.manifest,'utf8'));
  assert.ok(manifest.observations.some((item:HostObservation)=>item.path===nearer&&(item.kind==='fileExists'&&item.value===false||item.kind==='file'&&item.value===null)),'the failed nearer scope lookup is recorded');
  writeFileSync(nearer,'{"type":"module"}');
  const stale=oracleExecution(prepared),snapshot=execute(root,stale,'src/deep/main.ts');assert.equal(snapshot.status,0,snapshot.stderr);assert.equal(snapshot.stdout,'false\n');assert.deepEqual(oracleLoaderReady(stale),{ready:true});
  const final=oracleOwner.finishOracleSnapshot(prepared);assert.equal(final.ready,false);if(!final.ready)assert.match(final.why,/filesystem (file|fileExists|entries) changed/);
  const fresh=(await prepare(root,'src/deep/main.ts',extra)),current=execute(root,fresh,'src/deep/main.ts');
  assert.equal(current.status,0,current.stderr);assert.equal(current.stdout,'true\n');
}

async function checkTsxNodeParity(t:TestContext){
  for(const jsx of ['react-jsx','preserve']){
    const root=workspace(t,{
      'src/main.ts':"import {value} from './value.tsx'; console.log(value);\n",
      'src/value.tsx':'export const value:number=19;\n',
      'src/value.ts':'export const value:number=23;\n',
    },{jsx});
    ordinaryProject(root,['src/main.ts','src/value.tsx']);
    const extra={roots:[join(root,'src/main.ts'),join(root,'src/value.tsx')]};
    const run=async ()=>{
      const prepared=(await prepare(root,'src/main.ts',extra)),stored=JSON.parse(readFileSync(prepared.manifest,'utf8'));
      const oracle=execute(root,prepared),bare=spawnSync(process.execPath,['--no-warnings',join(dirname(prepared.manifest),stored.sources[join(root,'src/main.ts')])],{encoding:'utf8',env:fixtureEnvironment(t)});
      assert.equal(oracle.status,bare.status,oracle.stderr);assert.equal(oracle.stdout,bare.stdout);
      if(jsx==='preserve'){assert.equal(oracle.status,1);assert.match(oracle.stderr,/ERR_UNKNOWN_FILE_EXTENSION/);}
      else{assert.equal(oracle.status,0,oracle.stderr);assert.equal(oracle.stdout,'19\n');}
      return oracle;
    };
    const subject=await run();rmSync(join(root,'src/value.ts'));const control=await run();
    assert.equal(subject.status,control.status);assert.equal(subject.stdout,control.stdout);
  }
}

async function checkNegativeZero(t:TestContext){
  const root=workspace(t,{"src/main.ts":"enum E { NegativeZero=-0 } console.log(JSON.stringify([Object.is(E.NegativeZero,-0),Object.is(-0,-0)]));\n"});
  const run=execute(root,(await prepare(root)));
  assert.equal(run.status,0,run.stderr);assert.equal(run.stdout,"[false,true]\n");
}

async function checkProjectNodeParity(t:TestContext){
  const root=workspace(t,{
    "src/main.ts":`import {value} from './value.js';
class Base { declare item:number; constructor() { let current=0; Object.defineProperty(this,'item',{configurable:true,get(){return current;},set(v:number){current=v;console.log('set',v);}}); } }
class Derived extends Base { item=7; }
new Derived(); console.log(value,import.meta.url===${JSON.stringify(pathToFileURL("PLACEHOLDER").href)});
`,
    "src/value.ts":"export const value:number=13;\n",
  },{useDefineForClassFields:false});
  const entry=join(root,"src/main.ts");
  writeFileSync(entry,readFileSync(entry,"utf8").replace(pathToFileURL("PLACEHOLDER").href,pathToFileURL(entry).href));
  const prepared=(await prepare(root)),reference=bare(root,prepared),run=execute(root,prepared);
  t.diagnostic(JSON.stringify({control:'import-meta-url',old:'set 7\n13 true\n',plainNode:{status:reference.status,stdout:reference.stdout,stderr:reference.stderr}}));
  assert.equal(reference.status,0,reference.stderr);assert.equal(reference.stdout,"set 7\n13 false\n");
  assert.equal(run.status,reference.status,run.stderr);assert.equal(run.stdout,reference.stdout);
}

async function checkCommonJsFilename(t:TestContext){
  const root=workspace(t,{"src/main.ts":"export const value:number=9; console.log(value, __filename.endsWith('/src/main.ts'));\n"},
    {module:"NodeNext",moduleResolution:"nodenext"});
  writeFileSync(join(root,"package.json"),'{"type":"commonjs"}');
  const prepared=(await prepare(root)),reference=bare(root,prepared),run=execute(root,prepared);
  t.diagnostic(JSON.stringify({control:'commonjs-filename',old:'9 true\n',plainNode:{status:reference.status,stdout:reference.stdout,stderr:reference.stderr}}));
  assert.equal(reference.status,0,reference.stderr);assert.equal(reference.stdout,"9 false\n");
  assert.equal(run.status,reference.status,run.stderr);assert.equal(run.stdout,reference.stdout);
}

async function checkJavaScriptEntry(t:TestContext){
  const root=workspace(t,{
    "src/main.js":"import {value} from './value.ts'; console.log(value,import.meta.url.endsWith('/src/main.js'));\n",
    "src/value.ts":"enum E { Value=19 } export const value=E.Value;\n",
  });
  const run=execute(root,(await prepare(root,"src/main.js")),"src/main.js");
  assert.equal(run.status,0,run.stderr);assert.equal(run.stdout,"19 true\n");
}

async function checkOriginalSourceStack(t:TestContext){
  const root=workspace(t,{"src/main.ts":`class Box {
  constructor(public value:number) {}
}
function fail():never {
  const box=new Box(3);
  throw new Error('stack-'+box.value);
}
fail();
`},{sourceMap:true});
  const entry=join(root,"src/main.ts");
  const run=execute(root,(await prepare(root)));assert.equal(run.status,1,run.stderr);
  const locations=(text:string)=>[...text.matchAll(/main\.ts:(\d+):\d+/g)].map(match=>Number(match[1]));
  // The migration comparison runs on Node24. Future Node versions removed
  // that flag; they still owe the exact source-line assertions below.
  if(Number(process.versions.node.split('.')[0])===24){
    const old=spawnSync(process.execPath,["--experimental-transform-types","--no-warnings",entry],{env:fixtureEnvironment(t),encoding:"utf8"});
    assert.equal(old.status,1,old.stderr);assert.deepEqual(locations(run.stderr),locations(old.stderr));
  }
  assert.ok(locations(run.stderr).includes(6));assert.ok(locations(run.stderr).includes(8));
  assert.match(run.stderr,/Error: stack-3/);
}

async function checkBootstrapIdentity(t:TestContext){
  const root=workspace(t,{"src/main.ts":"console.log('must-not-run');\n"}),prepared=(await prepare(root));
  const altered=changedSnapshot(prepared,records=>{(records.get('descriptor') as OracleRuntimeDescriptor).identity.typescript.version='wrong';});
  const execution=oracleExecution(altered),changed=execute(root,execution);assert.notEqual(changed.status,0);assert.equal(changed.stdout,"");
  assert.match(changed.stderr,/oracle TypeScript emit identity mismatch/);
  assert.equal(oracleLoaderReady(execution).ready,false);
  const env={...fixtureEnvironment(t)};delete env.NTS_ORACLE_EMIT_MANIFEST;
  const missing=spawnSync(process.execPath,["--import",ORACLE_LOADER,join(root,"src/main.ts")],{encoding:"utf8",env});
  assert.notEqual(missing.status,0);assert.match(missing.stderr,/oracle emit manifest is missing/);
}

function checkPortableBundle(t:TestContext){
  const root=workspace(t,{"src/main.ts":"enum E { Value=42 } console.log(E.Value);\n"});
  writeFileSync(join(root,"tsconfig.json"),JSON.stringify({compilerOptions:{target:"ESNext",module:"ESNext",moduleResolution:"bundler",noEmit:true},include:["src"]}));
  const assets=join(root,"assets");mkdirSync(assets);writeFileSync(join(assets,"package.json"),'{"type":"module"}');
  copyModuleClosure(["tooling/differential/oracle-emit.ts",...ORACLE_EXECUTION_FILES.map(name=>"tooling/differential/"+name)],assets);
  const entry=join(assets,"tooling/differential/oracle-emit.ts");
  const prepared=spawnSync(process.execPath,[entry,"--prepare",join(root,"src/main.ts"),join(root,"emitted"),join(root,"tsconfig.json")],{
    encoding:"utf8",cwd:root,env:{...fixtureEnvironment(t),NTS_ORACLE_TYPESCRIPT:toolchain},
  });
  assert.equal(prepared.status,0,prepared.stderr);
  const configured:OraclePrepared=JSON.parse(prepared.stdout);
  assert.ok(configured.args.some(arg=>arg.startsWith("data:text/javascript,")&&decodeURIComponent(arg).includes("assets/oracle-loader.mjs")));
  for(const name of [...ORACLE_EXECUTION_FILES,"oracle-emit.ts","oracle-loader.ts","oracle-filesystem.ts","oracle-runtime.ts","oracle-resolution.ts","oracle-assets.ts","oracle-toolchain.json"])
    assert.deepEqual(readFileSync(join(dirname(configured.manifest),"assets",name)),readFileSync(join(assets,"tooling/differential",name)));
  assert.deepEqual(configured.identity,oracleIdentity(toolchain));
  const run=execute(root,oracleExecution(configured));assert.equal(run.status,0,run.stderr);assert.equal(run.stdout,"42\n");
}
async function checkCommonJsSyntax(t:TestContext){
  const root=workspace(t,{"src/main.ts":"console.log(this===module.exports);\n"});
  writeFileSync(join(root,"package.json"),'{"type":"commonjs"}');
  assert.equal(execute(root,(await prepare(root))).stdout,"true\n");
  writeFileSync(join(root,"src/main.ts"),"export const value=1; console.log(this===undefined,value);\n");
  const prepared=(await prepare(root)),reference=bare(root,prepared),run=execute(root,prepared);
  t.diagnostic(JSON.stringify({control:'commonjs-module-syntax',old:{status:0,stdout:'true 1\n'},plainNode:{status:reference.status,stdout:reference.stdout,stderr:reference.stderr}}));
  assert.equal(reference.status,1,reference.stderr);assert.match(reference.stderr,/SyntaxError: Unexpected token 'export'/);
  assert.equal(run.status,reference.status,run.stderr);assert.equal(run.stdout,reference.stdout);
  assert.match(run.stderr,/SyntaxError: Unexpected token 'export'/);assert.deepEqual(oracleLoaderReady(prepared),{ready:true});
}

async function checkApplicationEvents(t:TestContext){
  const root=workspace(t,{
    "preload.ts":"declare global { var fromPreload:number; } globalThis.fromPreload=17; export {};\n",
    "src/main.ts":"declare global { var fromPreload:number; } await Promise.resolve(); console.log(globalThis.fromPreload); console.error('error-output'); process.exitCode=7; export {};\n",
  });
  ordinaryProject(root,['preload.ts','src/main.ts']);
  const prepared=(await prepare(root,"src/main.ts",{preloads:[join(root,"preload.ts")]}));
  const run=execute(root,{...prepared,args:[...prepared.args,"--import",pathToFileURL(join(root,"preload.ts")).href]});
  assert.equal(run.status,7,run.stderr);assert.equal(run.stdout,"17\n");assert.equal(run.stderr,"error-output\n");
}

async function checkDynamicImportErrors(t:TestContext){
  const body="try{const value=await import('./target.ts');console.log(value.value);}catch(error){console.log(error!==null&&typeof error==='object'&&'code' in error?error.code:'other');}\ntry{await import('./target.ts',JSON.parse('null'));}catch(error){console.log(error instanceof TypeError?'TypeError':'other');}\nexport {};\n";
  for(const present of [true,false]){
    // The ambient type describes either runtime outcome without suppressing a
    // diagnostic. Only the target file differs between the control and subject.
    const files:Record<string,string>={'src/main.ts':body,'src/modules.d.ts':"declare module '*.ts' {export const value:number;}\n"};
    if(present)files['src/target.ts']='export const value:number=19;\n';
    const root=workspace(t,files),prepared=(await prepare(root));
    const reference=bare(root,prepared),actual=execute(root,prepared);
    assert.equal(reference.status,0,reference.stderr);assert.equal(actual.status,0,actual.stderr);
    assert.equal(reference.stdout,present?'19\nTypeError\n':'ERR_MODULE_NOT_FOUND\nTypeError\n');
    assert.equal(actual.stdout,reference.stdout);
    assert.deepEqual(oracleLoaderReady(prepared),{ready:true},'a recorded literal absence is an ordinary Node failure');
  }
}

async function assertProducerOverlayRefusal(root:string,outputRoots:string[]=[]){
  const worker=new OracleWorker(join(root,'worker'),toolchain);
  const overlayError=/checking overlay config is a program input/;
  let reply:ProgramEmission|undefined;
  try{
    await assert.rejects(worker.prepareBatch([{
      entry:join(root,'src/main.mts'),directory:join(root,'scratch'),outputRoots,
    }],async(...args)=>{
      const result=await boundedCompiler(...args);
      reply=JSON.parse(result.stdout) as ProgramEmission;
      return result;
    }),overlayError);
    assert.match(reply?.instrument??'',overlayError,'the compiler producer itself must hold an overlaid module');
    assert.deepEqual(reply?.outputs,[]);
  }finally{worker.close();}
}

async function checkCheckingOverlay(t:TestContext){
  for(const self of [false,true]){
    const target=self?'tsconfig.json':'data.json';
    const root=workspace(t,{'src/main.mts':`import config from '../${target}' with {type:'json'};console.log(config.compilerOptions.noEmit);\n`},
      {noEmit:false,resolveJsonModule:true,module:'nodenext',moduleResolution:'nodenext'});
    cpSync(join(root,'tsconfig.json'),join(root,'data.json'));
    const reference=join(root,'reference'),compiler=verifyToolchain(toolchain).compiler;
    const args=['--project',join(root,'tsconfig.json'),'--noEmit','false','--emitDeclarationOnly','false','--rewriteRelativeImportExtensions','true','--outDir',reference,'--rootDir',root,'--pretty','false'];
    const emitted=spawnSync(compiler,args,{env:fixtureEnvironment(t),cwd:root,encoding:'utf8'});assert.equal(emitted.status,0,emitted.stdout+emitted.stderr);
    const stock=spawnSync(process.execPath,[join(reference,'src/main.mjs')],{env:fixtureEnvironment(t),cwd:root,encoding:'utf8'});
    t.diagnostic(JSON.stringify({kind:'stock-config-json',self,compiler,args,emit:{status:emitted.status,stdout:emitted.stdout,stderr:emitted.stderr},run:{status:stock.status,stdout:stock.stdout,stderr:stock.stderr}}));
    assert.equal(stock.status,0,String(stock.stderr));assert.equal(stock.stdout,'false\n');
    if(!self){
      const prepared=(await prepare(root,'src/main.mts',{outputRoots:[reference]})),run=execute(root,prepared,'src/main.mts');
      assert.equal(run.status,0,run.stderr);assert.equal(run.stdout,stock.stdout);assert.deepEqual(oracleLoaderReady(prepared),{ready:true});
    }else await assertProducerOverlayRefusal(root,[reference]);
  }
}

async function checkPlacementOverlay(t:TestContext){
  for(const self of [false,true]){
    const root=workspace(t,{'src/main.mts':`import data from '../dependency/${self?'tsconfig.json':'data.json'}' with {type:'json'};console.log(data.compilerOptions.outDir);\n`,
      'dependency/value.ts':'export const value=19;\n'}, {resolveJsonModule:true,module:'nodenext',moduleResolution:'nodenext'});
    const owner=join(root,'dependency/tsconfig.json');
    writeFileSync(owner,JSON.stringify({extends:join(REPOSITORY,'tsconfig.fixtures.json'),compilerOptions:{composite:true,declaration:true,emitDeclarationOnly:true,noEmit:false,outDir:'./not-built',types:[]},files:['value.ts'],include:[]})+'\n');
    cpSync(owner,join(root,'dependency/data.json'));
    const file=join(root,'tsconfig.json'),config=JSON.parse(readFileSync(file,'utf8'));
    writeFileSync(file,JSON.stringify({...config,references:[{path:'./dependency'}]})+'\n');
    if(self){await assertProducerOverlayRefusal(root);continue;}
    const prepared=(await prepare(root,'src/main.mts')),run=execute(root,prepared,'src/main.mts');
    assert.equal(run.status,0,run.stderr);assert.equal(run.stdout,'./not-built\n');
    assert.deepEqual(oracleLoaderReady(prepared),{ready:true});
  }
}

async function checkCompilerOwners(t:TestContext){
  for(const kind of ['package','two-owner'] as const){
    const specifier=kind==='two-owner'?'../dependency/value.ts':'mapped/value.ts';
    const body=kind==='two-owner'
      ?'const seen:number[]=[];class Base {} Object.defineProperty(Base.prototype,"item",{set(value:number){seen.push(value);}});class Derived extends Base{item=7;}new Derived();export const value=seen.length===1?19:23;\n'
      :'export const value=19;\n';
    const root=workspace(t,{
      'src/main.ts':`import {value} from ${JSON.stringify(specifier)};console.log(value);\n`,
      'dependency/value.ts':body,
      'dependency/package.json':JSON.stringify({name:'mapped',type:'module',exports:{'./value.ts':'./value.ts'}}),
    },{paths:{'mapped/*':['./dependency/*']}});
    const dependency=join(root,'dependency'),owner=join(dependency,'tsconfig.json');
    writeFileSync(owner,JSON.stringify({extends:join(REPOSITORY,'tsconfig.fixtures.json'),compilerOptions:{
      rootDir:dependency,types:[],...(kind==='two-owner'?{target:'es2021'}:{})},files:['value.ts'],include:[]})+'\n');
    mkdirSync(join(root,'node_modules'));symlinkSync('../dependency',join(root,'node_modules/mapped'));
    const prepared=(await prepare(root)),run=execute(root,prepared);
    assert.equal(run.status,0,run.stderr);assert.equal(run.stdout,'19\n');
    assert.deepEqual(oracleLoaderReady(prepared),{ready:true});
    if(kind==='package'){
      const record=JSON.parse(readFileSync(join(dirname(prepared.manifest),'program/program-result.json'),'utf8')) as ProgramEmission;
      assert.ok(record.deferredImports.some(imported=>imported.specifier===specifier&&imported.target===join(dependency,'value.ts')&&imported.diagnostic.code===2877));
    }
    const manifest=JSON.parse(readFileSync(prepared.manifest,'utf8'));
    const group=manifest.groups.find((group:oracleOwner.EmitGroup)=>group.project===owner);
    assert.ok(group,'the package target keeps its own nearest project');
    assert.ok(group.emitted[join(dependency,'value.ts')],'the exact checker target has a producer-owned executable');
    const sourceIndex=JSON.parse(readFileSync(join(dirname(prepared.manifest),'source-index.json'),'utf8'));
    const parent=sourceIndex.files.find((file:OracleRuntimeRoute)=>file.source===join(root,'src/main.ts'));
    const child=sourceIndex.files.find((file:OracleRuntimeRoute)=>file.source===join(dependency,'value.ts'));
    assert.equal(relative(dirname(parent.execution),child.execution),'../dependency/value.js','owner output positions preserve the source relation');
  }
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
  await checkRuntimeFilesystemIdentity(t);
  await checkLargeDriver(t);
  await checkPromisifiedFilesystem(t);
  await checkNearestPackageScope(t);
  await checkTsxNodeParity(t);
  await checkNegativeZero(t);
  await checkProjectNodeParity(t);
  await checkCommonJsFilename(t);
  await checkJavaScriptEntry(t);
  await checkOriginalSourceStack(t);
  await checkBootstrapIdentity(t);
  checkPortableBundle(t);
  await checkCommonJsSyntax(t);
  await checkApplicationEvents(t);
  await checkDynamicImportErrors(t);
  await checkPlacementOverlay(t);
  await checkCheckingOverlay(t);
  await checkCompilerOwners(t);
  const current=observePinnedPrograms(fixtureEnvironment(t)),regenerate=' Regenerate with oracle-program-observations.ts --record.';
  assert.equal(current.version,programObservations.version,'oracle Program observation schema changed.'+regenerate);
  assert.equal(current.typescript,programObservations.typescript,'oracle Program TypeScript pin changed.'+regenerate);
  assert.equal(current.inputsSha256,programObservations.inputsSha256,'oracle Program observation inputs changed.'+regenerate);
  assert.deepEqual(current.defaults,programObservations.defaults,'oracle Program option defaults changed.'+regenerate);
  assert.deepEqual(Object.keys(current.samples),Object.keys(programObservations.samples),'oracle Program sample population changed.'+regenerate);
  for(const [name,observation] of Object.entries(programObservations.samples))
    assert.deepEqual(current.samples[name],observation,'oracle Program observation changed for '+name+'.'+regenerate);
});
