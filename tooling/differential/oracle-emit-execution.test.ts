import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {basename,dirname,join,relative} from 'node:path';
import {test} from 'node:test';
import {fileURLToPath,pathToFileURL} from 'node:url';
import {runInNewContext} from 'node:vm';
import {promisify} from 'node:util';
import {observeOracleAssets} from './oracle-assets.ts';
import {classifyOraclePreparation} from './oracle-batch.ts';
import {closeOracleExecution,OracleWorker,TypeScriptDiagnosticError,oracleExecution,oracleLoaderReady,type OraclePrepared,type OracleRuntimeNode,type OracleRuntimeRoute} from './oracle-emit.ts';
import {programWorkerFixture} from './oracle-program-worker-fixture.ts';
import programObservations from './oracle-program-observations.json' with {type:'json'};
import {ORACLE_PROGRAM_SAMPLES} from './oracle-program-case-inputs.ts';
import {assertOracleBootstrapIdentity,captureOracleRecipeIdentity,checkedOracleRuntimeSourceRoutes,oracleBootstrapURL,oracleExecutionDriver,oracleModuleHooks,ORACLE_RUNTIME_FILES} from './oracle-runtime.ts';
import {packageIdentity} from './oracle-services.ts';
import {executionObservations,hookObservations,observed,ownerEmissionObservations,requiredObservation} from './oracle-test-observations.ts';
import {captureToolchain,toolchainFact,type OracleToolchainIO,type ToolchainRecords} from './oracle-toolchain.ts';

const hash=(body:string|Buffer)=>createHash('sha256').update(body).digest('hex');
const url=(path:string)=>pathToFileURL(path).href;
const NODE_READY='{"version":1,"status":"ready"}\n';
const code=(source:string)=>source.trimEnd()+'\n';
function program(text:string,output=text){
  const project={roots:['src/main.ts'],outputs:[{file:'src/main.js',source:'src/main.ts',text:output}]};
  const f=programWorkerFixture({'src/main.ts':text},{'tsconfig.json':project});
  return {...f,project};
}
function sample(name:keyof typeof ORACLE_PROGRAM_SAMPLES){
  const record=programObservations.samples[name as keyof typeof programObservations.samples];
  assert.ok(record,'missing pinned Program '+name);
  const input=ORACLE_PROGRAM_SAMPLES[name];
  return programWorkerFixture(input.files,{'tsconfig.json':{roots:input.roots,outputs:record.outputs,options:record.options,imports:'imports' in record?record.imports:undefined}});
}
function stdout(body:string,globals:Record<string,unknown>={}){
  const rows:string[]=[];
  const exports={};
  runInNewContext('(function(exports,module){'+body+'\n}).call(exports,exports,module)',{
    console:{log:(...args:unknown[])=>rows.push(args.join(' ')+'\n')},exports,module:{exports},...globals,
  });
  return rows.join('');
}
function published(f:ReturnType<typeof programWorkerFixture>,ready:OraclePrepared,source='src/main.ts'){
  return f.data.read(f.published(ready,source)).toString('utf8');
}
function instrument(f:ReturnType<typeof executionObservations>,reason?:string){
  const own=oracleExecution(f.prepared,undefined,[],f.io);
  try{
    f.append(own.loaderState,NODE_READY);
    if(reason)f.append(own.loaderState,JSON.stringify({version:1,status:'instrument',reason})+'\n');
    return oracleLoaderReady(own);
  }finally{closeOracleExecution(own);}
}
function nonePublished(f:ReturnType<typeof programWorkerFixture>,root:string){
  assert.equal(f.data.entries(root).some(path=>basename(path)==='manifest.json'),false,'rejected batch publishes no ready member');
}

function assetObservations(){
  const root='/application',contents=new Map([[root+'/data.txt','captured sibling']]);
  const events:string[]=[],exports=new Map<string,unknown>();
  const path=(file:string|URL)=>file instanceof URL?fileURLToPath(file):join(root,file);
  const exists=(file:string|URL)=>contents.has(path(file));
  const read=(file:string|URL)=>{const value=contents.get(path(file));if(value===undefined)throw Object.assign(Error('missing '+path(file)),{code:'ENOENT'});return value;};
  Object.defineProperty(exists,promisify.custom,{value:async(file:string|URL)=>exists(file)});
  const fs={exists,existsSync:exists,readFileSync:read,readdirSync:read,statSync:read};
  const promises={opendir:async(file:URL)=>read(file),access:async(file:URL)=>read(file)};
  observeOracleAssets({trees:[{tree:root,paths:['data.txt'],identity:p=>p}],instrument:reason=>events.push(reason)},{
    fs,promises,cwd:()=>root,writeOnly:1,syncExports:()=>{for(const [key,value] of Object.entries(fs))exports.set(key,value);},
  });
  return {root,fs,promises,events,exports,file:(name:string)=>pathToFileURL(join(root,name))};
}

test("captured runtime assets preserve fs identity and caught misses hold only their execution",async()=>{
  const {fs,promises,events,exports,file}=assetObservations(),execution=executionObservations();
  assert.equal(fs.readFileSync,exports.get('readFileSync'));
  assert.equal(fs.readFileSync(file('data.txt')),'captured sibling');
  const probes=[['exists',fs.existsSync],['read',fs.readFileSync],['opendir',promises.opendir],['readdir',fs.readdirSync],['stat',fs.statSync],['access',promises.access]] as const;
  for(const [key,probe] of probes){
    const result=await Promise.resolve().then(()=>probe(file('missing-'+key))).catch(error=>error.code);
    assert.equal(result,key==='exists'?false:'ENOENT');
    const event=events.pop()!;
    assert.match(event,/runtime asset was not captured: .*missing-/);
    assert.equal(instrument(execution,event).ready,false);
  }
  assert.equal(fs.readFileSync(file('data.txt')),'captured sibling');
  assert.deepEqual(events,[]);
  assert.deepEqual(instrument(execution),{ready:true});
});

test("every external JavaScript load needs a captured owner",()=>{
  const f=hookObservations(),outside='/outside/value.mjs',owned=f.root+'/outside/value.mjs';
  const body='export const value=19;\n',context={format:'module',conditions:['node','import'],importAttributes:{}};
  f.file(owned,body);f.assets.set(outside,owned);
  const node=(_file:string)=>({format:'module',source:body});
  assert.equal(f.hook.load(url(owned),context,node).source,body);
  for(const changed of [false,true]){
    let called=false;
    assert.throws(()=>f.hook.load(url(outside),context,()=>{called=true;return {format:'module',source:changed?'export const value=23;':body};}),/no matching captured owner: .*value\.mjs/);
    assert.equal(called,false,'unobserved module code never executes');
  }
  assert.equal(f.hook.load(url(owned),context,node).source,body);
  f.currentBytes.set(owned,Buffer.from('export const value=23;'));
  assert.throws(()=>f.hook.load(url(owned),context,()=>({format:'module'})),/filesystem file changed:/);
});

test("an owned large module driver preserves stdin and a CommonJS program's own format",()=>{
  const f=executionObservations(),driver='/oracle/owned/driver.mjs';
  const body="console.log('driver',this===undefined); const value=await import('/src/main.ts');console.log(value.value);\n//"+'padding'.repeat(45000)+'\n';
  assert.ok(Buffer.byteLength(body)>262144,'the complete driver exceeds Linux single-argument limits');
  f.write(driver,body);
  const io={...f.io,realpath:(file:string)=>file,read:(file:string)=>Buffer.from(f.text(file))};
  const absent=oracleExecution(f.prepared,undefined,[],io),own=oracleExecution(f.prepared,driver,[],io);
  try{
    assert.equal(oracleLoaderReady(absent).ready,false);
    const record=JSON.parse(f.text(join(dirname(own.loaderState),'module-inputs.json')));
    const identity=f.prepared.snapshot;assert.ok(identity);
    const verify=(value:unknown)=>oracleExecutionDriver(value,identity.manifestSha256,io.read,io.realpath);
    assert.deepEqual(verify(record),{path:driver,sha256:hash(body)});
    assert.ok(own.args.every(arg=>!arg.includes('padding')));
    f.write(driver,body+'// changed\n');
    assert.throws(()=>verify(record),/execution driver changed/);
    f.write(driver,body);
    assert.throws(()=>verify({...record,manifestSha256:'f'.repeat(64)}),/execution module input identity mismatch/);
  }finally{closeOracleExecution(absent);closeOracleExecution(own);}
});

test("promisified filesystem probes preserve callable properties and observe caught missing assets",async()=>{
  const {fs,events,exports,file}=assetObservations(),execution=executionObservations();
  const exists=promisify(fs.exists),descriptor=Object.getOwnPropertyDescriptor(fs.exists,promisify.custom)!;
  assert.equal(fs.exists,exports.get('exists'));
  assert.equal(exists,descriptor.value);
  assert.deepEqual([descriptor.writable,descriptor.enumerable,descriptor.configurable],[false,false,false]);
  for(const name of ['data.txt','missing.txt']){
    const result=await exists(file(name));
    assert.deepEqual([typeof result,result],['boolean',name==='data.txt']);
    const reason=events.pop();
    if(name==='data.txt')assert.deepEqual(instrument(execution,reason),{ready:true});
    else{
      assert.match(reason??'',/runtime asset was not captured: .*missing\.txt/);
      assert.equal(instrument(execution,reason).ready,false);
    }
  }
  assert.deepEqual(instrument(execution),{ready:true});
});

test("one NodeNext program preserves mixed mts and cts output goals",async()=>{
  const f=sample('mixed-node-next'),ready=await f.worker.prepare(f.request('src/main.mts'));
  assert.match(published(f,ready,'src/main.mts'),/from ['"]\.\/c\.cjs['"].*[\s\S]*from ['"]\.\/m\.mjs['"]/);
  assert.match(published(f,ready,'src/c.cts'),/exports\.c = 19/);
  assert.match(published(f,ready,'src/m.mts'),/export const m = 23/);
});

test("package TS exports retain emitted providers and governed bare CommonJS holds",async()=>{
  for(const suffix of ['ts','mts','cts'] as const){
    const f=sample(({ts:"node-package-ts",mts:"node-package-mts",cts:"node-package-cts"} as const)[suffix]),ready=await f.worker.prepare(f.request('src/main.'+suffix));
    const provider='src/index.'+suffix;
    assert.match(published(f,ready,provider),/Value/);
    const h=hookObservations();
    if(suffix==='cts'){
      assert.throws(()=>h.hook.resolve('pkg',h.context(undefined,['node','require']),()=>assert.fail('bare CommonJS cannot call Node')),/unproved CommonJS route: pkg/);
      assert.match(published(f,ready,provider),/exports\.value = Choice\.Value/);
    }else{
      const selected=h.root+'/app/index.mjs';h.file(selected,'export const value=19;');
      assert.equal(h.hook.resolve(url(selected),h.context(),specifier=>({url:specifier,format:'module'})).url,url(selected));
    }
  }
});

test("a newly nearer package scope invalidates a captured script goal",async()=>{
  const f=program('console.log(this===undefined);\n'),nearer=f.path('src/package.json');
  Object.assign(f.project,{probes:['src/package.json']});
  const ready=await f.worker.prepare(f.request());
  assert.equal(stdout(published(f,ready)),'false\n');
  assert.ok(f.json(ready.manifest).observations.some((row:{path:string;value:unknown})=>row.path===nearer&&row.value===null),'missing scope lookup is recorded');
  f.data.write(nearer,'{"type":"module"}');
  assert.equal(stdout(published(f,ready)),'false\n');
  const health=f.finish(ready);assert.equal(health.ready,false);
  if(!health.ready)assert.match(health.why,/filesystem (file|fileExists|entries|runtimeKind) changed/);
  const fresh=await f.worker.prepare(f.request());
  const index=f.json(join(dirname(fresh.manifest),'source-index.json'));
  assert.ok(index.files.some((row:OracleRuntimeRoute)=>row.source===f.path('src/main.ts')));
});

test("a rewritten TSX import ignores an unrelated TS sibling",async()=>{
  for(const name of ['tsx-rewrite','tsx-preserve'] as const){
    const f=sample(name),ready=await f.worker.prepare(f.request());
    const main=published(f,ready),value=published(f,ready,'src/value.tsx');
    assert.match(main,/from ['"]\.\/value\.jsx?['"]/);
    assert.match(value,/value = 19/);
    assert.equal(f.json(ready.manifest).sources[f.path('src/value.ts')],undefined);
  }
});

test("rewritten imports stay in the owning emitted project",async()=>{
  const body='import {value} from "./value.js"; console.log(value);\n',roots=['src/main.ts','src/value.ts'];
  const f=programWorkerFixture({'src/main.ts':body,'src/value.ts':'export const value=19;','other/value.ts':'export const value=23;'},{
    'tsconfig.json':{roots,outputs:[{file:'src/main.js',source:roots[0],text:body,imports:['./value.js']},{file:'src/value.js',source:roots[1],text:'export const value=19;'}],imports:{'src/main.ts':[{text:'./value.js',target:'src/value.ts'}]}},
    'other/tsconfig.json':{roots:['other/value.ts'],outputs:[{file:'other/value.js',source:'other/value.ts',text:'export const value=23;'}]},
  });
  const ready=await f.worker.prepare(f.request(undefined,undefined,{preloads:[{entry:f.path('other/value.ts'),project:f.path('other/tsconfig.json')}]}));
  assert.match(published(f,ready,'src/value.ts'),/19/);
  assert.match(published(f,ready,'other/value.ts'),/23/);
  assert.notEqual(dirname(f.published(ready,'src/value.ts')),dirname(f.published(ready,'other/value.ts')));
});

test("captured emitted routes preserve query and fragment module identity",()=>{
  const f=hookObservations(),file=f.root+'/app/value.js',source='/app/value.ts';
  f.file(file,'export const value=19;');
  const route={source,execution:file} as NonNullable<ReturnType<typeof f.io.compiled>>;
  f.sources.set(source,[route]);
  f.routes.set(file,route);
  const next=(specifier:string)=>({url:specifier,format:'module'});
  assert.equal(f.hook.resolve('./value.ts',f.context(),next).url,url(file));
  assert.equal(f.hook.resolve('./value.js?token=1#part',f.context(),next).url,url(file)+'?token=1#part');
});

test("conflicting captured routes hold instead of selecting a parent context",()=>{
  const f=hookObservations(),first=f.root+'/app/main.mjs',second=f.root+'/app/other.mjs',value=f.root+'/app/value.js',different=f.root+'/app/different.js';
  for(const path of [first,second,value,different])f.file(path,'');
  const source='/app/main.ts',route=(execution:string)=>({source,execution} as NonNullable<ReturnType<typeof f.io.compiled>>);
  f.routes.set(first,route(first));f.routes.set(second,route(second));f.sources.set(source,[route(first),route(second)]);
  assert.equal(f.hook.resolve('./value.js',f.context(first),()=>({url:url(value),format:'module'})).url,url(value));
  assert.throws(()=>f.hook.resolve('./value.js',f.context(first),(_specifier,context)=>({url:url(context?.parentURL===url(first)?value:different),format:'module'})),/ambiguous oracle emitted import contexts/);
});

test("a caught missing emitted route stays an instrument failure",()=>{
  const f=hookObservations(),execution=executionObservations();
  try{f.hook.resolve('../hidden/late.js',f.context(),()=>assert.fail('uncaptured request reached Node'));}catch{}
  assert.match(f.events[0]??'',/resolution context was not captured: .*; unprepared direct module request/);
  assert.equal(instrument(execution,f.events[0]).ready,false);
});

test("native outcome output leaves prepared source listings intact; source writes still hold",async()=>{
  const f=program('console.log(7);\n');
  f.data.mkdir('/native-output');
  const ready=await f.worker.prepare(f.request());
  f.data.write('/native-output/program.c','/* native output */\n');
  assert.equal(stdout(published(f,ready)),'7\n');
  assert.deepEqual(f.finish(ready),{ready:true});
  const stale=await f.worker.prepare(f.request());
  f.data.write(f.path('out/program.c'),'/* misplaced output */\n');
  assert.equal(stdout(published(f,stale)),'7\n');
  const health=f.finish(stale);assert.equal(health.ready,false);
  if(!health.ready)assert.match(health.why,/filesystem (entries|runtimeEntries) changed:/);
});

test("program emit resolves namespace merging and ambient const enums",async()=>{
  const f=sample('namespace-enums'),ready=await f.worker.prepare(f.request());
  assert.equal(stdout(published(f,ready)),'[4,20,3,8]\n');
  assert.deepEqual(f.finish(ready),{ready:true});
  const manifest=f.json(ready.manifest);
  assert.deepEqual(manifest.identity,ready.identity);
  assert.equal(manifest.groups[0].options.target,13);
  assert.equal(f.data.exists(ready.manifest),true,'the caller still owns its evidence');
});

test("enum constant folding follows TypeScript while a plain negative zero keeps its sign",async()=>{
  const f=sample('enum-negative-zero'),ready=await f.worker.prepare(f.request());
  assert.equal(stdout(published(f,ready)),'[false,true]\n');
});

test("project options and emitted import/module identity match plain Node",async()=>{
  const f=sample('set-fields'),ready=await f.worker.prepare(f.request());
  assert.equal(stdout(published(f,ready)),'setter 7\n');
  assert.equal(f.json(ready.manifest).groups[0].options.useDefineForClassFields,false);
  const emitted=f.published(ready,'src/main.ts');
  assert.notEqual(url(emitted),f.url('src/main.ts'));
});

test("CommonJS emitted filename identity matches plain Node",async()=>{
  const f=sample('commonjs-filename'),ready=await f.worker.prepare(f.request());
  assert.equal(stdout(published(f,ready),{__filename:f.published(ready,'src/main.ts')}),'9 false\n');
});

test("an explicit CommonJS scope handles emitted script and module syntax as plain Node",async()=>{
  const f=program('console.log(this===module.exports);\n'),ready=await f.worker.prepare(f.request());
  assert.equal(stdout(published(f,ready)),'true\n');
  const exported=program('export const value=1; console.log(this===undefined,value);\n'),other=await exported.worker.prepare(exported.request());
  assert.throws(()=>stdout(published(exported,other)),/Unexpected token 'export'/);
  assert.deepEqual(exported.finish(other),{ready:true});
});

test("JavaScript entries keep Node's loader and their TypeScript imports use emit",()=>{
  const f=hookObservations(),authored='/app/main.js',source='/app/value.ts',entry=f.root+authored,output=f.root+'/app/value.js';
  f.file(entry,"import {value} from './value.ts';");
  f.file(output,'export const value=19;');
  f.assets.set(authored,entry);
  f.sources.set(source,[{source,execution:output} as NonNullable<ReturnType<typeof f.io.compiled>>]);
  const next=(specifier:string)=>({url:specifier,format:'module'});
  assert.equal(f.hook.resolve(url(authored),{...f.context(),parentURL:undefined},next).url,url(entry));
  assert.equal(f.hook.resolve('./value.ts',f.context(entry),next).url,url(output));
});

test("an uncaught stack retains the old oracle's original source lines",async()=>{
  const f=sample('original-stack'),ready=await f.worker.prepare(f.request());
  const output=f.published(ready,'src/main.ts'),map=f.json(output+'.oracle.map');
  assert.equal(map.sources.length,1);
  assert.match(map.sources[0],/src\/main\.ts$/);
  assert.match(published(f,ready),/throw new Error\('stack-' \+ box.value\)/);
  assert.match(map.mappings,/^[A-Za-z0-9+,;/]+$/);
});

test("preloads, async output and explicit exit remain the application's events",()=>{
  const f=executionObservations(),preload='/oracle/owned/preload.cjs';
  const own=oracleExecution({...f.prepared,args:['--require',preload]},undefined,[],f.io);
  try{
    assert.deepEqual(own.args,['--require',preload]);
    f.append(own.loaderState,NODE_READY);
    assert.deepEqual(oracleLoaderReady(own),{ready:true});
  }finally{closeOracleExecution(own);}
});

test("fresh preparation cannot reuse an earlier emitted source",async()=>{
  const firstBody=code('console.log(1);'),secondBody=code('console.log(2);'),f=program(firstBody);
  const first=await f.worker.prepare(f.request());
  f.data.write(f.path('src/main.ts'),secondBody);
  f.project.outputs[0]!.text=secondBody;f.observeSyntax(secondBody,[]);
  const second=await f.worker.prepare(f.request());
  assert.notEqual(first.manifest,second.manifest);
  assert.equal(stdout(published(f,second)),'2\n');
  assert.equal(stdout(published(f,first)),'1\n');
  const final=f.finish(first);
  assert.equal(final.ready,false);
  if(!final.ready)assert.match(final.why,/oracle filesystem file changed/);
  f.data.write(f.path('src/main.ts'),firstBody);
  f.project.outputs[0]!.text=firstBody;
  assert.equal(f.finish(first),final,'a restored original cannot erase the held final result');
  const restored=await f.worker.prepare(f.request());
  assert.equal(stdout(published(f,restored)),'1\n');
  assert.deepEqual(f.finish(restored),{ready:true});
});

function toolchainObservations(){
  const root='/typescript',native='/native',platform='observed-platform';
  const files=new Map(Object.entries({
    '/typescript/package.json':'{"version":"7.1.0-beta"}',
    '/typescript/lib/sdk.js':'one',
    '/native/package.json':'{}',
    '/native/lib/tsc':'first',
    '/native/lib/lib.es5.d.ts':'interface Array<T> {}',
  }).map(([path,body])=>[path,Buffer.from(body)]));
  const read=(path:string)=>requiredObservation('toolchain byte',files,path);
  const directory=(path:string)=>{
    const children=new Map<string,boolean>();
    for(const file of files.keys())if(file.startsWith(path+'/')){
      const [name,...rest]=relative(path,file).split('/');
      children.set(name!,rest.length>0);
    }
    if(!children.size)throw Error('missing toolchain directory: '+path);
    return [...children].map(([name,dir])=>({name,isDirectory:()=>dir,isFile:()=>!dir}));
  };
  const executable=native+'/lib/tsc';
  const identity=packageIdentity(root,executable,native,{read,directory});
  const record:ToolchainRecords={version:1,platforms:{[platform]:{...identity,executable:'lib/tsc',nativePackage:'native'}},
    execution:{manifestVersion:3,options:'typescript-program-node-owned-v1',args:[]}};
  const io=observed<OracleToolchainIO>('installed toolchain',{
    read,directory,platform,realpath(path){assert.equal(path,root);return path;},records:()=>record,
    resolveNative(at,name){assert.equal(at,root);assert.equal(name,'native');return native+'/package.json';},
  });
  const capture=()=>captureToolchain(root,io);
  return {root,files,identity,executable,native,platform,record,io,capture};
}

function runtimeAssets(){
  const files=new Map(ORACLE_RUNTIME_FILES.map(name=>[name.replace(/^\.\//,''),Buffer.from('owned asset '+name)]));
  const root=new URL('./',import.meta.url);
  const read=(name:string)=>requiredObservation('bootstrap asset',files,name);
  return {files,read,recipe:(toolchain=toolchainObservations())=>{
    toolchain.record.execution.options='typescript-sync-program-v3';
    files.set('oracle-toolchain.json',Buffer.from(JSON.stringify(toolchain.record)));
    const identity=captureOracleRecipeIdentity(toolchain.identity,path=>read(relative(fileURLToPath(root),fileURLToPath(path))));
    toolchain.record.execution.options=identity.options;
    return {identity,toolchain};
  }};
}

test("a missing or different oracle identity is refused before application code",()=>{
  const f=runtimeAssets(),{identity,toolchain}=f.recipe();
  assertOracleBootstrapIdentity(identity,toolchain.record,toolchain.platform,f.read);
  const validate=(value:typeof identity)=>assertOracleBootstrapIdentity(value,toolchain.record,toolchain.platform,f.read);
  assert.throws(()=>validate({...identity,typescript:{...identity.typescript,version:'wrong'}}),/oracle TypeScript emit identity mismatch/);
  assert.throws(()=>validate(undefined as unknown as typeof identity),/oracle TypeScript emit identity mismatch/);
});

test('a literal dynamic ESM request preserves both a present module and a caught absence',()=>{
  for(const present of [true,false]){
    const f=hookObservations(),target=f.root+'/app/target.mjs',main=f.root+'/app/main.mjs';
    if(present)f.file(target,'export const value=19;');
    f.file(main,'');
    f.entries.set('resolve\0'+JSON.stringify([main,'./target.ts',{}]),present?{url:url(target),format:'module'}:undefined);
    const miss=Object.assign(Error('missing module'),{code:'ERR_MODULE_NOT_FOUND'});
    const resolution=observed<NonNullable<typeof f.io.descriptor.resolution>>('Node resolution session',{
      conditions:{esm:['node','import'],cjs:['node','require']},
    });
    const f2={...f.io,plainParents:new Set(present?[]:[url(main)]),descriptor:{...f.io.descriptor,resolution}};
    const hook=oracleModuleHooks(f2);
    if(present)assert.equal(hook.resolve('./target.ts',f.context(),()=>assert.fail('captured route must bypass live Node')).url,url(target));
    else{
      assert.throws(()=>hook.resolve('./target.ts',f.context(),()=>{throw miss;}),error=>error===miss);
    }
    assert.deepEqual(f.events,[],'an ordinary Node rejection does not hold the instrument');
  }
});

test("a caught unprepared dynamic import stays an instrument after exit zero",()=>{
  const f=hookObservations();
  try{f.hook.resolve('../hidden/late.ts',f.context(),()=>assert.fail('uncaptured request reached Node'));}catch{}
  assert.match(f.events[0]??'',/TypeScript import was not prepared: .*late\.ts/);
  assert.equal(instrument(executionObservations(),f.events[0]).ready,false);
});

test("package identity changes when a published compiler input changes",()=>{
  const f=toolchainObservations(),inspect=()=>packageIdentity(f.root,f.executable,f.native,f.io);
  const first=inspect();f.files.set(f.root+'/lib/sdk.js',Buffer.from('two'));
  const second=inspect();assert.notEqual(first.packageSha256,second.packageSha256);
  f.files.set(f.executable,Buffer.from('second'));
  assert.notEqual(second.nativeSha256,inspect().nativeSha256);
});

test("copied oracle assets run outside their source tree with an explicit toolchain",()=>{
  const f=runtimeAssets(),{identity,toolchain}=f.recipe();
  const mount='/copied/assets',copy=new Map([...f.files].map(([file,bytes])=>[join(mount,file),Buffer.from(bytes)]));
  copy.set(join(mount,'oracle-loader.mjs'),Buffer.from('compiled bootstrap'));
  const readAt=(file:string)=>requiredObservation('copied oracle assets',copy,file);
  const read=(file:string)=>readAt(join(mount,file));
  const bootstrap=oracleBootstrapURL(url(mount+'/oracle-loader.ts'),new Map([...copy].map(([path,bytes])=>[path,hash(bytes)])),readAt,error=>{throw error;});
  assert.equal(bootstrap,url('/copied/assets/oracle-loader.mjs'));
  assertOracleBootstrapIdentity(identity,toolchain.record,toolchain.platform,read);
  for(const [file,bytes] of f.files)assert.deepEqual(read(file),bytes);
});

test("different owned scratch roots preserve authenticated manifest facts and Node flags",async()=>{
  const f=program('console.log(19);\n'),first=await f.worker.prepare(f.request(undefined,'/first'));
  const second=await f.worker.prepare(f.request(undefined,'/deeper/second'));
  assert.notEqual(dirname(first.manifest),dirname(second.manifest));
  const normalize=(ready:OraclePrepared)=>{
    const directory=dirname(ready.manifest),stored=f.json(ready.manifest);
    const sourceIndex=f.data.read(join(directory,'source-index.json'));
    assert.equal(hash(sourceIndex),stored.outputs['source-index.json']);
    stored.outputs['source-index.json']={contents:JSON.parse(sourceIndex.toString())};
    return JSON.stringify(stored).replaceAll(directory,'@snapshot');
  };
  assert.deepEqual(first.args,second.args);
  assert.equal(normalize(first),normalize(second));
  for(const ready of [first,second])assert.equal(stdout(published(f,ready)),'19\n');
});

test('worker output prefixes exclude owned outputs without serializing unrelated namespaces',async()=>{
  const f=program('console.log(19);\n'),owned=f.path('owned-output'),workerPath=f.path('worker');
  f.data.write(join(owned,'must-not-copy.cjs'),'throw Error("output is not an input");');
  const shared=[owned,workerPath,...Array.from({length:256},(_,index)=>'/unrelated-oracle-outputs/case-'+index)];
  const worker=new OracleWorker(workerPath,'/typescript',shared,73,f.io);
  shared.push(f.root);
  try{
    const [ready]=await worker.prepareBatch([f.request()],f.run);
    const index=f.json(join(dirname(ready.manifest),'source-index.json'));
    for(const tree of index.trees){
      assert.ok(tree.coverage.excluded.includes(owned));
      assert.ok(!tree.coverage.excluded.some((path:string)=>path.startsWith('/unrelated-oracle-outputs')));
    }
    assert.equal(f.json(ready.manifest).inputs[join(owned,'must-not-copy.cjs')],undefined);
    assert.equal(stdout(published(f,ready)),'19\n');
  }finally{worker.close();}
  const overlap=new OracleWorker('/overlap-worker','/typescript',[f.path('src')],73,f.io);
  try{await assert.rejects(overlap.prepareBatch([f.request(undefined,'/overlap-output')],f.run),/output namespace overlaps source input/);}
  finally{overlap.close();}
});

test("missing capability and changed package bytes fail before execution",()=>{
  const f=toolchainObservations();
  assert.throws(()=>captureToolchain('',observed<OracleToolchainIO>('missing capability',{})),/NTS_ORACLE_TYPESCRIPT is missing/);
  f.files.set(f.root+'/package.json',Buffer.from('{"version":"7.1.0-beta"}\n'));
  assert.throws(f.capture,/root package hash mismatch: expected [a-f0-9]{64}; actual [a-f0-9]{64}/);
});

test("a changed native executable is refused against its recorded hash",()=>{
  const f=toolchainObservations();
  assert.deepEqual(f.capture().identity,f.identity);
  f.files.set(f.executable,Buffer.concat([requiredObservation('native execution',f.files,f.executable),Buffer.from([0])]));
  assert.throws(f.capture,/packageSha256 mismatch: expected [a-f0-9]{64}; actual [a-f0-9]{64}/);
});

const assignmentError='src/main.ts(1,7): error TS2322: Type \'string\' is not assignable to type \'number\'.';
test('a failed shared owner is attributed to every dependent member while independent members run',async()=>{
  const f=programWorkerFixture({'src/main.ts':'console.log(19);\n','invalid/src/main.ts':"const value:number='wrong';"},
    {'tsconfig.json':{roots:['src/main.ts'],outputs:[{file:'src/main.js',source:'src/main.ts',text:'console.log(19);\n'}]},
      'invalid/tsconfig.json':{roots:['invalid/src/main.ts'],outputs:[],diagnostics:assignmentError}});
  const bad=f.path('invalid/tsconfig.json'),good=f.path('tsconfig.json');
  const preload={entry:f.path('invalid/src/main.ts'),project:bad};
  const requests=[0,1,2].map(i=>f.request(undefined,'/member-'+i,i<2?{preloads:[preload]}:{}));
  await assert.rejects(f.worker.prepareBatch(requests,f.run),error=>error instanceof TypeScriptDiagnosticError&&error.diagnostics.includes('TS2322'));
  assert.deepEqual(f.commands,[bad,bad,good]);
  for(const [index,{directory}] of requests.entries()){
    const path=f.data.entries(directory).find(path=>basename(path)===(index<2?'member-result.json':'program-result.json'));
    assert.ok(path);
    const result=f.json(path);
    if(index<2){assert.equal(result.status,'diagnostic');assert.equal(result.project,bad);assert.match(result.diagnostics,/TS2322/);}
    else assert.equal(result.diagnostics,'');
    nonePublished(f,directory);
  }
  const owner=ownerEmissionObservations([],assignmentError);
  assert.match(owner.run().diagnostics,/TS2322/);
  assert.match(owner.run().diagnostics,/TS2322/);
  assert.deepEqual(owner.calls.map(call=>call.mode),['held','hit']);
});

test("one batch preserves eight independent projects and attributes a type error",async()=>{
  const projects=Object.fromEntries(Array.from({length:8},(_,i)=>['p'+i+'/tsconfig.json',
    {roots:['p'+i+'/src/main.ts'],outputs:i===3?[]:[{file:'p'+i+'/src/main.js',source:'p'+i+'/src/main.ts',text:'console.log('+i+');\n'}],
      diagnostics:i===3?assignmentError:undefined}]));
  const sources=Object.fromEntries(Array.from({length:8},(_,i)=>['p'+i+'/src/main.ts',i===3?"const value:number='wrong';\n":'console.log('+i+');\n']));
  const f=programWorkerFixture(sources,projects);
  const requests=Array.from({length:8},(_,i)=>f.request('p'+i+'/src/main.ts','/batch-member-'+i,{project:f.path('p'+i+'/tsconfig.json')}));
  await assert.rejects(f.worker.prepareBatch(requests,async(...args)=>{
    const result=await f.run(...args),record=JSON.parse(result.stdout),rejected=args[2]===f.path('p3');
    assert.equal((record.diagnostics.match(/TS2322/g)??[]).length,rejected?1:0);
    assert.equal(args[2],dirname(record.project));
    if(rejected)assert.equal(join(args[2],record.diagnostics.split('(')[0]),f.path('p3/src/main.ts'));
    return result;
  }),/oracle TypeScript.*TS2322/s);
  assert.equal(f.commands.length,8);
  for(const request of requests)nonePublished(f,request.directory);
  const attributed=[];
  for(const request of requests){
    try{attributed.push({prepared:await f.worker.prepare(request)});}
    catch(error){attributed.push(classifyOraclePreparation(error));}
  }
  const rejected=attributed[3]!;
  assert.ok('instrument' in rejected);
  assert.match(rejected.instrument,/TS2322/);
  assert.equal('prepared' in rejected,false);
  assert.equal(attributed.filter(member=>'prepared' in member).length,7);
  for(const [i,member] of attributed.entries()){
    if(i===3)continue;
    assert.ok('prepared' in member);
    assert.equal(stdout(published(f,member.prepared,'p'+i+'/src/main.ts')),i+'\n');
    const inventory=Object.keys(f.json(member.prepared.manifest).outputs).join('\n');
    for(let j=0;j<8;j++)if(i!==j)assert.ok(!inventory.includes('/p'+j+'/'),inventory);
  }
});

test("a canceled batch publishes no ready manifest after its compiler drains",async()=>{
  const f=program('console.log(7);\n'),controller=new AbortController();
  await assert.rejects(f.worker.prepareBatch([f.request(undefined,'/canceled')],async(...args)=>{
    const result=await f.run(...args);controller.abort();return result;
  },controller.signal),/canceled before publication/);
  nonePublished(f,'/canceled');
  const next=await f.worker.prepare(f.request());
  assert.equal(stdout(published(f,next)),'7\n');
});

test("an interrupted compiler leaves its batch unmeasured and singleton attribution is independent",async()=>{
  const f=program('console.log(11);\n'),interrupted=Error('oracle batch not measured: SIGKILL');
  await assert.rejects(f.worker.prepareBatch([f.request(undefined,'/killed')],async()=>{throw interrupted;}),/not measured: SIG/);
  nonePublished(f,'/killed');
  const good=await f.worker.prepare(f.request(undefined,'/singleton'));
  assert.equal(stdout(published(f,good)),'11\n');
});

test("a captured worker is independent of a changed installed declaration library",async()=>{
  const toolchain=toolchainObservations(),captured=toolchain.capture(),name='lib/lib.es5.d.ts',path=join(toolchain.native,name);
  const old=requiredObservation('captured declaration library',captured.nativeFiles,name),f=program('console.log(19);\n');
  toolchain.files.set(path,Buffer.concat([old,Buffer.from('\n// changed origin\n')]));
  assert.throws(toolchain.capture,/nativePackageSha256 mismatch: expected [a-f0-9]{64}; actual [a-f0-9]{64}/);
  assert.equal(toolchainFact(captured,{kind:'file',path,value:hash(old)}),true);
  assert.equal(toolchainFact(captured,{kind:'file',path,value:hash(toolchain.io.read(path))}),false);
  const ready=await f.worker.prepare(f.request());
  assert.equal(stdout(published(f,ready)),'19\n');
});

test("append-only loader events retain either parent/child instrument order and reject incomplete streams",()=>{
  const fixture=executionObservations(),loaderState=fixture.prepared.loaderState;
  const ready=JSON.stringify({version:1,status:'ready'})+'\n';
  const instrument=JSON.stringify({version:1,status:'instrument',reason:'child undeclared input'})+'\n';
  const check=(raw:string)=>{const own=oracleExecution(fixture.prepared,undefined,[],fixture.io);try{fixture.write(own.loaderState,raw);return oracleLoaderReady(own);}finally{closeOracleExecution(own);}};
  assert.equal(oracleLoaderReady({loaderState}).ready,false);
  for(const raw of [ready,ready+ready]){
    assert.deepEqual(check(raw),{ready:true});
  }
  for(const raw of [ready+instrument,instrument+ready,'','{}\n','null\n','[]\n','{\n',ready.trimEnd(),ready+'\n',
    JSON.stringify({version:2,status:'ready'})+'\n',JSON.stringify({version:1,status:'ready',extra:true})+'\n']){
    assert.equal(check(raw).ready,false,raw);
  }
});

test("nested children cannot overwrite an instrument event, and file executions share no status path",()=>{
  const f=executionObservations();
  const hold='{"version":1,"status":"instrument","reason":"TypeScript import was not prepared: /unprepared.ts"}\n';
  const before=oracleExecution(f.prepared,undefined,[],f.io);
  assert.equal(oracleLoaderReady(before).ready,false,'a new file cannot inherit ready');
  const runs=[hold+NODE_READY,NODE_READY+hold,NODE_READY].map(events=>{
    const own=oracleExecution(f.prepared,undefined,[],f.io);
    f.append(own.loaderState,events);return own;
  });
  try{
    const [first,second,third]=runs;
    for(const own of [first!,second!]){
      const health=oracleLoaderReady(own);assert.equal(health.ready,false);
      if(!health.ready)assert.match(health.why,/was not prepared.*unprepared\.ts/);
    }
    assert.deepEqual(oracleLoaderReady(third!),{ready:true});
    assert.equal(new Set(runs.map(own=>own.loaderState)).size,3);
  }finally{for(const own of runs)closeOracleExecution(own);}
});

test("overlapping roots with conflicting emitted bytes hold before any batch manifest is ready",async()=>{
  const source='src/main.ts',body='export class Box { value=7; }';
  const f=programWorkerFixture({[source]:body},{
    'tsconfig.json':{roots:[source],outputs:[{file:'src/main.js',source,text:body}]},
    'other.json':{roots:[source],outputs:[{file:'src/main.js',source,text:'export class Box { constructor() { this.value = 7; } }'}],options:{useDefineForClassFields:false}},
  });
  await assert.rejects(f.worker.prepare(f.request(undefined,'/scratch',{preloads:[{entry:f.path(source),project:f.path('other.json'),roots:[f.path(source)]}]})),/conflicting emitted TypeScript source/);
  nonePublished(f,'/scratch');
});

test('the source index cannot redirect a prepared root to another valid output',()=>{
  const source='/project/main.ts',other='/project/value.ts',group='/project/tsconfig.json',output='/snapshot/output',execution='/snapshot/run';
  const a={source,project:group,group,output:output+'/main.js',execution:execution+'/main.js',sourceSha256:hash('main')} as OracleRuntimeRoute;
  const b={...a,source:other,output:output+'/value.js',execution:execution+'/value.js',sourceSha256:hash('value')};
  const nodes=new Map([a,b].flatMap(item=>[item.output,item.execution].map(file=>[file,{compiled:{source:item.source}} as OracleRuntimeNode] as const)));
  const owners={owner:()=>({project:group,output}),route:(path:string)=>path,treeFor:(path:string)=>path.startsWith(execution),
    input:(path:string)=>path===source?a.sourceSha256:b.sourceSha256,node:(path:string)=>nodes.get(path),hash:(path:string)=>nodes.has(path)?hash('same'):undefined};
  const check=(path:string,route:OracleRuntimeRoute)=>checkedOracleRuntimeSourceRoutes(path,[route],owners,error=>{throw error;});
  assert.equal(check(source,a)?.[0]?.source,source);
  assert.equal(check(other,b)?.[0]?.source,other);
  assert.throws(()=>check(source,{...a,output:b.output,execution:b.execution}),/source route has no exact owner/);
});
