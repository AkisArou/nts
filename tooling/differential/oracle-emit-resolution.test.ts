import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {dirname,join} from 'node:path';
import {test} from 'node:test';
import {pathToFileURL} from 'node:url';
import {runInNewContext} from 'node:vm';
import * as oracleOwner from './oracle-emit.ts';
import {closeOracleExecution,oracleExecution,oracleLoaderReady,TypeScriptDiagnosticError,type OracleRuntimeRoute} from './oracle-emit.ts';
import {parseOraclePackageMetadata} from './oracle-filesystem.ts';
import {
  oracleBootstrapURL,oracleModuleHooks,oraclePlainNodeInputs,qualifiesAuthoredCommonJS,oracleHarnessConsumer,parseOracleLoaderEvents,validateRuntimeObservations,
} from './oracle-runtime.ts';
import {executionObservations,hookObservations,ownerEmissionObservations} from './oracle-test-observations.ts';
import {programWorkerFixture} from './oracle-program-worker-fixture.ts';
import {ORACLE_PROGRAM_SAMPLES} from './oracle-program-case-inputs.ts';
import childEventGrammar from './oracle-child-events.json' with {type:'json'};
import programObservations from './oracle-program-observations.json' with {type:'json'};
import toolchainPin from './oracle-toolchain.json' with {type:'json'};

test('a module declaration that appears after preparation invalidates resolution',async()=>{
  const main='src/main.ts',module='node_modules/appearing-module',decl='/project/'+module+'/index.d.ts';
  const code="import {Choice} from 'appearing-module';console.log(Choice.A);";
  function prepare(hasDeclaration:boolean){
    const text=hasDeclaration?'console.log(7);':code;
    const f=programWorkerFixture({
      [main]:code,[module+'/package.json']:'{"type":"module","main":"index.js"}',[module+'/index.js']:'export const Choice={A:2};',
      ...(hasDeclaration?{[module+'/index.d.ts']:'export declare const enum Choice{A=7}'}:{}),
    },{
      'tsconfig.json':{roots:[main],outputs:[{file:'src/main.js',source:main,text,imports:hasDeclaration?[]:['appearing-module']}]},
    });
    const run=async(...args:Parameters<typeof f.run>)=>{
      const response=await f.run(...args),record=JSON.parse(response.stdout);
      record.observations.push({kind:'fileExists',path:decl,value:hasDeclaration});
      return {...response,stdout:JSON.stringify(record)};
    };
    return {...f,run};
  }
  const old=prepare(false),current=prepare(true);
  try{
    const [before]=await old.worker.prepareBatch([old.request()],old.run);
    const loaded=old.published(before,main);
    assert.equal(old.data.read(loaded).toString(),code);
    old.data.write(decl,'export declare const enum Choice{A=7}');
    assert.equal(old.data.read(loaded).toString(),code,'old output stays bound to its observation');
    const final=old.finish(before);assert.equal(final.ready,false);if(!final.ready)assert.match(final.why,/filesystem fileExists changed/);
    const [fresh]=await current.worker.prepareBatch([current.request()],current.run);
    assert.equal(current.data.read(current.published(fresh,main)).toString(),'console.log(7);');
    assert.deepEqual(current.finish(fresh),{ready:true});
  }finally{old.worker.close();current.worker.close();}
});

test('a consulted source directory listing is validated before prepared reuse',async()=>{
  const main='src/main.ts',body='console.log(1);';
  const f=programWorkerFixture({[main]:body},{'tsconfig.json':{roots:[main],outputs:[{file:'src/main.js',source:main,text:body}]}});
  const run=async(...args:Parameters<typeof f.run>)=>{
    const response=await f.run(...args),record=JSON.parse(response.stdout),directory=f.path('src');
    record.observations.push({kind:'entries',path:directory,value:f.data.directoryEntries(directory)});
    return {...response,stdout:JSON.stringify(record)};
  };
  try{
    const [prepared]=await f.worker.prepareBatch([f.request()],run);
    assert.equal(f.data.read(f.published(prepared,main)).toString(),body);
    f.data.write(f.path('src/added.ts'),'export const additional:number=3;');
    assert.equal(f.data.read(f.published(prepared,main)).toString(),body);
    const final=f.finish(prepared);assert.equal(final.ready,false);if(!final.ready)assert.match(final.why,/filesystem entries changed/);
    const [fresh]=await f.worker.prepareBatch([f.request()],run);
    assert.equal(f.data.read(f.published(fresh,main)).toString(),body);
    assert.deepEqual(f.finish(fresh),{ready:true});
  }finally{f.worker.close();}
});

test('a failed absolute request outside captured roots remains an instrument hold',()=>{
  for(const captured of [true,false]){
    const f=hookObservations(),target=f.root+'/outside/value.cjs';
    if(captured){f.roots.push(f.root+'/outside');f.packageFile(f.root+'/outside');f.file(target,'module.exports=19;');}
    const node=pathToFileURL(target).href;
    let called=false;
    const next=(request:string)=>{
      called=true;assert.equal(request,target);
      return {url:node,format:'commonjs' as const};
    };
    const run=()=>f.hook.resolve('/outside/value.cjs',f.context(f.root+'/app/main.cjs',['node','require']),next);
    if(captured){assert.deepEqual(run(),{url:node,format:'commonjs'});assert.ok(called);assert.deepEqual(f.events,[]);}
    else {assert.throws(run,/resolution context was not captured/);assert.equal(called,false);}
  }
});

function packageMainObservations(captured:boolean,targetPresent=true,deep=false){
  const f=hookObservations(),app=f.root+'/app',outside=f.root+'/outside',pkg=app+(deep?'/nested/pkg':'/pkg');
  f.packageFile(pkg,'../../outside/value.cjs');
  f.file(pkg+'/index.js','module.exports=17;');
  f.file(app+'/outside/value.cjs','module.exports=23;');
  f.dir(app+'/nested');
  f.put(app+'/alias',{kind:'symlink',link:deep?'nested/pkg':'pkg'});
  f.put(app+'/nested/alias',{kind:'symlink',link:deep?'pkg':'../pkg'});
  if(captured){
    f.roots.push(outside);f.packageFile(outside);
    if(targetPresent)f.file(outside+'/value.cjs','module.exports=19;');
  }
  const context=f.context(app+'/main.cjs',['node','require']);
  return {...f,app,outside,pkg,context};
}

test('a captured package alias retains its external main ownership boundary',()=>{
  for(const captured of [false,true]){
    const f=packageMainObservations(captured),alias=f.app+'/alias';
    assert.equal(f.identity(alias),f.pkg);
    const expected={url:pathToFileURL(f.outside+'/value.cjs').href,format:'commonjs' as const};
    let called=false;
    const run=()=>f.hook.resolve(alias,f.context,request=>{
      called=true;assert.equal(request,alias);return expected;
    });
    if(captured){assert.deepEqual(run(),expected);assert.ok(called);}
    else {assert.throws(run,/resolution context was not captured/);assert.equal(called,false);}
  }
});

test('main edges preserve logical directory depth with one canonical package owner',()=>{
  for(const deep of [false,true]){
    const f=packageMainObservations(true,true,deep),requests=[f.pkg,f.app+'/alias',f.app+'/nested/alias'];
    assert.ok(requests.every(path=>f.identity(path)===f.pkg));
    const answers=deep?[f.app,f.outside,f.app]:[f.outside,f.outside,f.app];
    const results=requests.map((path,index)=>f.hook.resolve(path,f.context,request=>{
      assert.equal(request,path,'Node receives the logical request, including its directory depth');
      const root=answers[index]!,file=root+(root===f.app?'/outside':'')+'/value.cjs';
      return {url:pathToFileURL(file).href,format:'commonjs'};
    }).url);
    assert.deepEqual(results,answers.map(root=>pathToFileURL(root+(root===f.app?'/outside':'')+'/value.cjs').href));
    assert.deepEqual(f.events,[]);
  }
});

test('an uncaptured main target cannot select a captured package fallback',()=>{
  for(const captured of [false,true]){
    const f=packageMainObservations(captured,false),fallback=pathToFileURL(f.pkg+'/index.js').href;
    const run=()=>f.hook.resolve(f.pkg,f.context,()=>{
      assert.ok(captured,'Node may select a fallback only after the main candidate is proved');
      return {url:fallback,format:'commonjs'};
    });
    if(captured){assert.equal(run().url,fallback);assert.deepEqual(f.events,[]);}
    else assert.throws(run,/resolution context was not captured/);
  }
});

test('a package main escape needs complete captured target authority for an ordinary failure',async t=>{
  for(const captured of [true,false])await t.test(captured?'captured missing target':'uncaptured missing target',()=>{
    const f=packageMainObservations(captured,false),target=f.outside+'/value.cjs';
    const missing=Object.assign(Error('main target does not exist'),{code:'MODULE_NOT_FOUND'});
    const run=()=>f.hook.resolve(f.pkg,f.context,()=>{assert.ok(captured);throw missing;});
    if(captured){
      assert.throws(run,error=>error===missing);
      assert.deepEqual(f.events,[]);
      const facts=f.io.runtimeQueryFacts(f.root,[{kind:'file',path:target}]);
      assert.ok(facts.some(row=>row.path===target&&row.kind==='runtimeKind'&&row.value===null));
      f.current.set(target,{kind:'file'});
      assert.throws(()=>validateRuntimeObservations(facts,f.io.replayRuntime,f.io.now),/runtimeKind changed: .*value.cjs/);
    }else assert.throws(run,/resolution context was not captured/);
  });
});

test('shared imports publish one owner and computed requests cannot borrow an unselected root',async()=>{
  const main='a/main.ts',preload='b/preload.ts',shared='shared/shared.ts',value='shared/value.ts';
  for(const complete of [true,false]){
    const mainCode="import {run} from '../shared/shared.ts';console.log(await run());";
    const preloadCode="import '../shared/shared.ts';";
    const body=(complete?"import './value.ts';\n":'')+"export async function run(){const spec='./value.js';return (await import(spec)).value;}";
    const f=programWorkerFixture({[main]:mainCode,[preload]:preloadCode,[shared]:body,[value]:'export const value:number=19;'},{
      'a/tsconfig.json':{roots:[main],inputs:[main,shared],imports:{[main]:[{text:'../shared/shared.ts',target:shared}]},
        outputs:[{file:'a/main.js',source:main,text:mainCode,imports:['../shared/shared.ts']}]},
      'b/tsconfig.json':{roots:[preload],inputs:[preload,shared],imports:{[preload]:[{text:'../shared/shared.ts',target:shared}]},
        outputs:[{file:'b/preload.js',source:preload,text:preloadCode,imports:['../shared/shared.ts']}]},
      'shared/tsconfig.json':{roots:[shared,value],imports:{[shared]:complete?[{text:'./value.ts',target:value}]:[]},
        outputs:[{file:'shared/shared.js',source:shared,text:body,imports:complete?['./value.js']:[]},
          {file:'shared/value.js',source:value,text:'export const value=19;'}]},
    });
    try{
      const prepared=await f.worker.prepare(f.request(main,'/out',{preloads:[{entry:f.path(preload),project:f.path('b/tsconfig.json')}]}));
      const manifest=f.json(prepared.manifest),index=f.json(join(dirname(prepared.manifest),'source-index.json'));
      const owners=index.files.filter((item:OracleRuntimeRoute)=>item.source===f.path(shared));
      assert.equal(owners.length,1);
      assert.equal(manifest.groups.find((group:oracleOwner.EmitGroup)=>group.output===owners[0].group).project,f.path('shared/tsconfig.json'));
      assert.equal(Object.hasOwn(manifest.sources,f.path(value)),complete);
      const hook=hookObservations(),target=hook.root+'/app/value.js';
      if(complete)hook.file(target,'export const value=19;');
      const run=()=>hook.hook.resolve('./value.js',hook.context(),()=>({url:pathToFileURL(target).href,format:'module'}));
      if(complete)assert.equal(run().url,pathToFileURL(target).href);
      else assert.throws(run,/unprepared direct module request/);
      assert.deepEqual(f.finish(prepared),{ready:true});
    }finally{f.worker.close();}
  }
});

test('Node resolution failures inside a captured application retain their ordinary error',()=>{
  for(const missing of [false,true]){
    const f=hookObservations(),path=f.root+'/app/value.cjs';
    if(!missing)f.file(path,'module.exports=19;');
    const noModule=Object.assign(Error('no such module'),{code:'MODULE_NOT_FOUND',path});
    const run=()=>f.hook.resolve(path,f.context(f.root+'/app/main.cjs',['node','require']),(request)=>{
      assert.equal(request,path);
      if(missing)throw noModule;
      return {url:pathToFileURL(request).href,format:'commonjs'};
    });
    if(missing)assert.throws(run,error=>error===noModule);
    else assert.deepEqual(run(),{url:pathToFileURL(path).href,format:'commonjs'});
    assert.deepEqual(f.events,[]);
  }
});

test('a covered Node resolution exception keeps its exact object identity',()=>{
  const f=hookObservations(),target=f.root+'/app/missing.cjs';
  const absent=Object.assign(Error('Cannot find module '+target),{code:'MODULE_NOT_FOUND'});
  const run=()=>f.hook.resolve(target,f.context(f.root+'/app/main.cjs',['node','require']),request=>{
    assert.equal(request,target);throw absent;
  });
  assert.throws(run,error=>error===absent&&absent.code==='MODULE_NOT_FOUND');
  assert.deepEqual(f.events,[],'a covered Node exception never becomes a tool hold');
});

test('same-worker package metadata follows fresh captured bytes at the same origin',()=>{
  const f=hookObservations(),pkg=f.root+'/app/pkg',context=f.context(f.root+'/app/main.cjs',['node','require']);
  for(const [file,value] of [['one.cjs',19],['two.cjs',23]] as const){
    f.packageFile(pkg,'./'+file);f.file(join(pkg,file),'module.exports='+value+';');
    const answer=f.hook.resolve(pkg,context,request=>{
      assert.equal(request,pkg);return {url:pathToFileURL(join(pkg,file)).href,format:'commonjs'};
    });
    assert.equal(answer.url,pathToFileURL(join(pkg,file)).href);
  }
  assert.deepEqual(f.events,[]);
});

test('captured main metadata matches Node for string, non-string and invalid fields',()=>{
  for(const [text,main,valid] of [
    ['{"main":"./value.cjs"}','./value.cjs',true],['{"main":null}',null,true],
    ['{"main":19}',null,true],['{"main":{}}',null,true],['{',null,false],
  ] as const){
    const f=hookObservations(),pkg=f.root+'/app/pkg',record=parseOraclePackageMetadata(text);
    assert.equal(record.valid,valid);assert.equal(record.main,main);
    f.file(pkg+'/package.json',text,{package:record});
    f.file(pkg+'/value.cjs','module.exports=19;');f.file(pkg+'/index.js','module.exports=23;');
    const failure=Object.assign(Error('invalid package config'),{code:'ERR_INVALID_PACKAGE_CONFIG'});
    const selected=pathToFileURL(join(pkg,main??'index.js')).href;
    const run=()=>f.hook.resolve(pkg,f.context(f.root+'/app/main.cjs',['node','require']),()=>{
      if(!valid)throw failure;
      return {url:selected,format:'commonjs'};
    });
    if(valid)assert.equal(run().url,selected);else assert.throws(run,error=>error===failure);
    assert.deepEqual(f.events,[]);
  }
});

test('a package.json directory remains a runtime asset rather than package metadata',async()=>{
  const entry='app/main.cjs',body='console.log("runtime entries");';
  const f=programWorkerFixture({[entry]:body,'app/assets/package.json/item.txt':'asset bytes'}, {});
  try{
    const prepared=await f.worker.prepare(f.request(entry,'/application',{project:null,runtimeRoots:[f.path('app')]}));
    const base=join(dirname(prepared.manifest),'tree/application',f.root.slice(1),'app/assets');
    assert.equal(f.data.kind(join(base,'package.json')),'directory');
    assert.equal(f.data.read(join(base,'package.json/item.txt')).toString(),'asset bytes');
    assert.deepEqual(f.finish(prepared),{ready:true});
  }finally{f.worker.close();}
});

test('runtime directory capture preserves dangling entries instead of deciding a changed listing',async()=>{
  const entry='app/main.cjs',f=programWorkerFixture({[entry]:'console.log("listing");','app/keep.txt':'19'}, {});
  f.data.link('absent.txt',f.path('app/link'));
  try{
    const prepared=await f.worker.prepare(f.request(entry,'/runtime',{project:null,runtimeRoots:[f.path('app')]}));
    const parent=join(dirname(prepared.manifest),'tree/application',f.root.slice(1),'app');
    assert.deepEqual(f.data.names(parent),['keep.txt','link','main.cjs']);
    assert.equal(f.data.linkText(join(parent,'link')),'absent.txt');
    assert.equal(f.data.bytes(join(parent,'link')),null);
    assert.deepEqual(f.finish(prepared),{ready:true});
  }finally{f.worker.close();}
});

test('literal internal link cycles retain Node errors and dangling-target appearance holds reuse',async()=>{
  const f=hookObservations(),a=f.root+'/app/a.mjs',b=f.root+'/app/b.mjs';
  f.put(a,{kind:'symlink',link:'b.mjs'});f.put(b,{kind:'symlink',link:'a.mjs'});
  assert.equal(f.identity(a),null);assert.deepEqual(f.identity.trace(a).aliases,[a,b]);
  const entry='app/main.cjs',project=programWorkerFixture({[entry]:'console.log("link");'}, {});
  project.data.link('absent.txt',project.path('app/link'));
  try{
    const prepared=await project.worker.prepare(project.request(entry,'/runtime',{project:null,runtimeRoots:[project.path('app')]}));
    project.data.write(project.path('app/absent.txt'),'now present');
    const final=project.finish(prepared);assert.equal(final.ready,false);
    if(!final.ready)assert.match(final.why,/filesystem (runtimeEntries|runtimeKind|fileExists) changed/);
  }finally{project.worker.close();}
});

test('relative runtime links outside declared roots hold before execution',async()=>{
  const entry='app/main.cjs',f=programWorkerFixture({[entry]:'console.log("unreachable");','outside/value.cjs':'module.exports=19;'}, {});
  f.data.link('../outside/value.cjs',f.path('app/escape'));
  try{
    await assert.rejects(f.worker.prepare(f.request(entry,'/runtime',{project:null,runtimeRoots:[f.path('app')]})),/runtime asset link escapes its captured roots/);
    assert.ok(!f.data.entries('/runtime').some(path=>path.endsWith('/manifest.json')));
  }finally{f.worker.close();}
});

test('authored CommonJS keeps Node lookup paths outside capture',()=>{
  const f=hookObservations(),parent='/app/authored.cjs',external='/outside/value.cjs';
  const plainParents=new Set([pathToFileURL(parent).href]),hooks=oracleModuleHooks({...f.io,plainParents});
  const context=f.context(parent,['node','require']),result={url:pathToFileURL(external).href,format:'commonjs' as const};
  const handlers={resolve:(request:string,received?:Partial<typeof context>)=>{
    assert.equal(request,'../outside/value.cjs');assert.equal(received,context);return result;
  }};
  assert.deepEqual(hooks.resolve('../outside/value.cjs',context,handlers.resolve),result);
  const receipts:string[]=[];
  const consumer=oracleModuleHooks({...f.io,plainParents,plainReceipt:file=>{receipts.push(file);}});
  const next={format:'commonjs' as const,source:'module.exports=19;'};
  assert.equal(consumer.load(result.url,{format:'commonjs',conditions:['node','require'],importAttributes:{}},()=>next),next);
  assert.deepEqual(receipts,[external]);assert.deepEqual(f.events,[]);
});

test('emitted CommonJS cannot borrow an authored JavaScript exemption',()=>{
  const f=hookObservations(),source='/app/main.cts',parent=f.root+'/app/main.cjs';
  const route={source,execution:parent};
  f.routes.set(parent,route);f.sources.set(source,[route]);
  const forged=oracleModuleHooks({...f.io,authoredInputs:new Set(['/app/main.cjs'])});
  assert.throws(()=>forged.resolve('./value.cjs',f.context(parent,['node','require']),()=>assert.fail('governed child reached Node')),
    /unproved CommonJS route/);
});

test('a direct emitted CommonJS output retains its provider role through a plain caller',()=>{
  const f=hookObservations(),parent='/app/plain.cjs',original='/app/provider.cts',output='/session/program/javascript/provider.cjs';
  const execution=f.root+'/app/provider.cjs',route={source:original,execution};
  f.file(execution,'exports.value=19;');f.routes.set(output,route);f.routes.set(execution,route);f.sources.set(original,[route]);
  const hooks=oracleModuleHooks({...f.io,plainParents:new Set([pathToFileURL(parent).href])});
  const calls:string[]=[];
  const result=hooks.resolve(output,f.context(parent,['node','require']),(request)=>{
    calls.push(request);return {url:pathToFileURL(request).href,format:'commonjs'};
  });
  assert.deepEqual(calls,[output,execution]);assert.equal(result.url,pathToFileURL(execution).href);
  assert.equal(f.io.plainLoads.has(pathToFileURL(output).href),false);
});

test('authored CommonJS transitions keep TypeScript providers governed',()=>{
  const f=hookObservations(),parent='/app/plain.cjs',source='/app/provider.ts',execution=f.root+'/app/provider.js';
  const route={source,execution};
  f.file(execution,'exports.value=19;');f.sources.set(source,[route]);f.routes.set(execution,route);
  const hooks=oracleModuleHooks({...f.io,plainParents:new Set([pathToFileURL(parent).href])});
  const context=f.context(parent,['node','require']),calls:string[]=[];
  const run=()=>hooks.resolve('./provider.ts',context,request=>{
    calls.push(request);
    return {url:pathToFileURL(request==='./provider.ts'?source:request).href,format:'commonjs'};
  });
  assert.equal(run().url,pathToFileURL(execution).href);assert.deepEqual(calls,['./provider.ts',execution]);
  f.sources.delete(source);assert.throws(run,/TypeScript import was not prepared/);
});

test('authored CommonJS admits its literal ESM closure and holds an unobserved computed target',async t=>{
  for(const literal of [true,false])await t.test(literal?'captured literal':'unobserved computed request',()=>{
    const f=hookObservations(),parent='/app/plain.cjs',source='/app/outside.mjs';
    const target=f.root+source,body='export const value=19;';
    if(literal){f.file(target,body);f.assets.set(source,target);}
    const hooks=oracleModuleHooks({...f.io,plainParents:new Set([pathToFileURL(parent).href])});
    const selected=hooks.resolve(source,f.context(parent,['node','require']),()=>({url:pathToFileURL(source).href,format:'module'}));
    const load=()=>hooks.load(selected.url,{format:'module',conditions:['node','import'],importAttributes:{}},()=>({format:'module',source:body}));
    if(literal){
      assert.equal(load().source,body);
      assert.equal(f.io.governedOriginals.get(pathToFileURL(source).href),pathToFileURL(target).href);
      assert.deepEqual(f.events,[]);
    }else assert.throws(load,/plain Node transition has no captured owner/);
  });
});

test('non-file ESM transitions hold before either authored or emitted code can run',()=>{
  const f=hookObservations(),url='data:text/javascript,export default 19',parent='/app/plain.cjs';
  const plainParents=new Set([pathToFileURL(parent).href]);
  for(const plain of [false,true]){
    const hooks=oracleModuleHooks({...f.io,plainParents:plain?plainParents:new Set()});
    const resolved=()=>hooks.resolve(url,f.context(parent),()=>({url,format:'module'}));
    if(plain)assert.equal(resolved().url,url);
    else assert.throws(resolved,/resolution context was not captured/);
    assert.throws(()=>hooks.load(url,{format:'module',conditions:['node','import'],importAttributes:{}},()=>assert.fail('non-file source reached Node load')),
      /module URL has no captured owner/);
  }
});

test('authored scope records grant neither a changed manifest nor foreign input bytes',()=>{
  const path='/app/main.cjs',captured='/session/tree/application'+path,digest='1'.repeat(64),manifest='2'.repeat(64);
  const input={version:1,manifestSha256:manifest,inputs:[{path,sha256:digest}]};
  const facts={captured:(source:string)=>source===path?captured:undefined,governed:()=>false,originalHash:()=>digest,runtimeHash:()=>digest};
  assert.deepEqual([...oraclePlainNodeInputs(input,manifest,facts)],[path]);
  assert.throws(()=>oraclePlainNodeInputs({...input,manifestSha256:'0'.repeat(64)},manifest,facts),/plain Node input identity mismatch/);
  assert.throws(()=>oraclePlainNodeInputs(input,manifest,{...facts,runtimeHash:()=> '0'.repeat(64)}),/plain Node input has no matching captured original/);
  assert.throws(()=>oraclePlainNodeInputs({...input,inputs:[{path:'/foreign.cjs',sha256:digest}]},manifest,facts),
    /plain Node input has no matching captured original/);
});

test('plain authored callers retain distinct public CommonJS search contexts',()=>{
  for(const synthetic of [false,true])for(const changed of [false,true]){
    const f=hookObservations();
    const caller='/app/main.cjs',mode=f.context(caller,['node','require']);
    const first='/app/node_modules/sample/index.js',alternate='/alternate/node_modules/sample/index.js';
    const replies=changed?(synthetic?[first,alternate]:[alternate,first]):[first,first];
    const hooks=oracleModuleHooks({...f.io,plainParents:new Set([mode.parentURL])});
    const resolved=[];
    for(const path of replies){
      const specifier=synthetic?'sample':path;
      const result=hooks.resolve(specifier,mode,(request,context)=>{
        assert.equal(context?.parentURL,mode.parentURL);assert.equal(request,specifier);
        return {url:pathToFileURL(path).href,format:'commonjs'};
      });
      resolved.push(result.url);
    }
    assert.deepEqual(resolved,replies.map(path=>pathToFileURL(path).href));
    assert.deepEqual(f.events,[]);
  }
});

test('a program cannot qualify a governed ESM parent as an authored CommonJS wrapper',()=>{
  const source='/app/governed.mts',plain='/app/plain.cjs',plainParents=new Set([pathToFileURL(plain).href]),authored=new Set([plain]);
  const inputs={governed:(file:string)=>file===source,captured:(file:string)=>[plain,source].includes(file),authored,plainParents};
  assert.ok(qualifiesAuthoredCommonJS(plain,undefined,inputs));
  assert.ok(!qualifiesAuthoredCommonJS(source,plain,inputs));
  assert.ok(!qualifiesAuthoredCommonJS('/uncaptured.cjs',plain,inputs));
});

test('a query or fragment cannot create another bootstrap authority',()=>{
  const f=hookObservations(),file='/session/assets/oracle-loader.ts',compiled='/session/assets/oracle-loader.mjs';
  const bytes=Buffer.from('export {};'),digest=createHash('sha256').update(bytes).digest('hex');
  const paths=new Map([[file,digest],[compiled,digest]]);
  let reads=0;
  const bootstrap=(url:URL|string)=>oracleBootstrapURL(url,paths,path=>{
    reads++;assert.equal(path,file);return bytes;
  },f.io.instrument);
  const url=pathToFileURL(file).href,own=pathToFileURL(compiled).href;
  assert.equal(bootstrap(url),own);assert.equal(reads,1);
  for(const suffix of ['?alt=1','#unowned'])assert.equal(bootstrap(url+suffix),undefined);
  assert.equal(reads,1,'a different URL never opens the authorized file');
});

test('governed absolute CommonJS holds when public extension keys expand its domain',()=>{
  const f=hookObservations(),request=f.root+'/app/pkg/value',fallback=request+'/index.js';
  f.file(fallback,'module.exports=23;');
  const nodeResult={url:pathToFileURL(fallback).href,format:'commonjs' as const};
  const run=()=>f.hook.resolve(request,f.context(f.root+'/app/main.cjs',['node','require']),selected=>{
    assert.equal(selected,request);return nodeResult;
  });
  assert.deepEqual(run(),nodeResult);assert.deepEqual(f.events,[]);
  f.extensions.push('/../../../outside.cjs');
  assert.throws(()=>f.hook.resolve(request,f.context(f.root+'/app/main.cjs',['node','require']),()=>{
    assert.fail('changed extension domain reached Node');
  }),/CommonJS extension domain/);
});

test('governed ESM proves the package domain before a successful main fallback',()=>{
  for(const captureOutside of [true,false]){
    const f=hookObservations(),pkg=f.root+'/app/node_modules/pkg',outside=f.root+'/outside';
    f.packageFile(pkg,'../../../outside/value.cjs');f.file(pkg+'/index.js','module.exports=23;');
    if(captureOutside){f.roots.push(outside);f.packageFile(outside);f.file(outside+'/value.cjs','module.exports=19;');}
    const result={url:pathToFileURL(outside+'/value.cjs').href,format:'commonjs' as const};
    const run=()=>f.hook.resolve('pkg',f.context(),request=>{
      assert.ok(captureOutside,'a successful fallback cannot hide the incomplete domain');
      assert.equal(request,'pkg');return result;
    });
    if(captureOutside){assert.deepEqual(run(),result);assert.deepEqual(f.events,[]);}
    else assert.throws(run,/resolution context was not captured.*incomplete module candidate/);
  }
});

test('program code without an authenticated driver cannot obtain a wrapper capability',()=>{
  const f=hookObservations();let grants=0;
  const grant=()=>{grants++;return {commonJS(){}};};
  const missing=oracleHarnessConsumer(()=>false,grant,f.io.instrument);
  assert.throws(missing,/unavailable or already consumed/);
  assert.equal(grants,0);assert.match(f.events[0]!,/harness capability is unavailable/);
  const owned=oracleHarnessConsumer(()=>true,grant,f.io.instrument);
  assert.equal(typeof owned().commonJS,'function');
  assert.throws(owned,/already consumed/);assert.equal(grants,1);
});

test('every reserved child bootstrap completes exactly once before owner readiness',()=>{
  const fixture=executionObservations();
  const line=(status:string,extra:Record<string,unknown>={})=>JSON.stringify({version:1,status,...extra})+'\n';
  const check=(raw:string)=>{const execution=oracleExecution(fixture.prepared,undefined,[],fixture.io);try{fixture.write(execution.loaderState,raw);const result=oracleLoaderReady(execution);assert.equal(oracleLoaderReady(execution),result);return result;}finally{closeOracleExecution(execution);}};
  const ready=line('ready'),start=line('child-start',{execution:'execution-one'}),end=line('child-begin',{execution:'execution-one'})+line('child-ready',{execution:'execution-one'});
  for(const raw of ['{\"version\":1.0,\"status\":\"ready\"}\n','{\"version\":1e0,\"status\":\"ready\"}\n',ready,ready+start+end,start+ready+end]){
    assert.deepEqual(check(raw),{ready:true});
  }
  for(const raw of ['{\"version\":\"1\",\"status\":\"ready\"}\n','{\"version\":true,\"status\":\"ready\"}\n',ready+start,ready+end,ready+start+start+end,ready+start+end+end,
    ready+start+line('child-ready',{execution:'execution-two'}),
    ready+line('child-start',{execution:'execution-'}),ready+line('child-start',{execution:'execution-one/child'}),
    ready+line('child-start',{execution:1}),ready+line('child-start',{execution:'execution-one',extra:true}),
    (ready+start+end).trimEnd(),ready+start+end+line('instrument',{reason:'child failed after bootstrap'})]){
    assert.equal(check(raw).ready,false,raw);
  }
});

test('an execution reads its retained stream after pathname replacement and caches that drained result',()=>{
  const fixture=executionObservations();
  const execution=oracleExecution(fixture.prepared,undefined,[],fixture.io),original=execution.loaderState+'.original';
  try{
    fixture.write(execution.loaderState,JSON.stringify({version:1,status:'ready'})+'\n');
    fixture.rename(execution.loaderState,original);
    fixture.write(execution.loaderState,JSON.stringify({version:1,status:'ready'})+'\n');
    fixture.append(original,JSON.stringify({version:1,status:'instrument',reason:'original stream owner'})+'\n');
    const result=oracleLoaderReady(execution);assert.deepEqual(result,{ready:false,why:'original stream owner'});
    fixture.write(original,JSON.stringify({version:1,status:'ready'})+'\n');
    assert.equal(oracleLoaderReady(execution),result,'the drained verdict belongs to that one execution');
  }finally{closeOracleExecution(execution);}
});

test('owned execution descriptors close after success, holds, failed launch and thrown errors',()=>{
  const fixture=executionObservations();
  assert.equal(typeof Reflect.get(oracleOwner,'closeOracleExecution'),'function');
  const before=fixture.count();
  for(let index=0;index<32;index++){
    const execution=oracleExecution(fixture.prepared,undefined,[],fixture.io),mode=index%4;
    assert.equal(fixture.count(),before+1);
    try{
      if(mode===3)throw Error('owned descriptor error control');
      if(mode===2){const run={error:Error('spawn missing-node ENOENT')};assert.ok(run.error);continue;}
      const raw=mode===0?JSON.stringify({version:1,status:'ready'})+'\n':'{';
      fixture.write(execution.loaderState,raw);assert.equal(oracleLoaderReady(execution).ready,mode===0);
    }catch(error){assert.equal(mode,3);assert.equal(String(error),'Error: owned descriptor error control');}
    finally{closeOracleExecution(execution);}
  }
  assert.equal(fixture.count(),before,'descriptor count must not grow across execution outcomes');
});

test('a successful Node result still needs an exact captured owner after domain proof',()=>{
  const f=hookObservations(),target=f.root+'/app/value.mjs';
  f.file(target,'export const value=19;');
  assert.equal(f.hook.resolve('./value.mjs',f.context(),()=>({url:pathToFileURL(target).href,format:'module'})).url,pathToFileURL(target).href);
  assert.throws(()=>f.hook.resolve('./value.mjs',f.context(),()=>({url:'file:///outside.mjs',format:'module'})),/resolved module has no captured owner/);
});

test('governed lookups revalidate queried package bytes, link text and file kind after bootstrap',async t=>{
  for(const mutation of ['package','link','kind'] as const)await t.test(mutation,()=>{
    const f=hookObservations(),app=f.root+'/app';
    let request:string,selected:string,change:()=>void;
    if(mutation==='package'){
      const pkg=app+'/node_modules/pkg';selected=pkg+'/value.cjs';
      f.packageFile(pkg,'./value.cjs');f.file(selected,'module.exports=19;');request='pkg';
      change=()=>{f.currentBytes.set(pkg+'/package.json',Buffer.from('{"main":"../../../outside/value.cjs"}'));};
    }else if(mutation==='link'){
      selected=app+'/one/value.mjs';request='./alias/value.mjs';
      f.file(selected,'export default 19;');f.put(app+'/alias',{kind:'symlink',link:'one'});
      change=()=>{f.current.set(app+'/alias',{kind:'symlink',link:'./one'});};
    }else{
      selected=app+'/value.mjs';request='./value.mjs';f.file(selected,'export default 19;');
      change=()=>{f.current.set(selected,{kind:'symlink',link:'./other.mjs'});};
    }
    const reference={url:pathToFileURL(selected).href,format:mutation==='package'?'commonjs' as const:'module' as const};
    const prepare=()=>f.hook.resolve(request,f.context(),()=>reference);
    assert.deepEqual(prepare(),reference);assert.deepEqual(f.events,[]);
    change();
    assert.throws(()=>f.hook.resolve(request,f.context(),()=>assert.fail('changed runtime query reached Node')),
      /filesystem (file|readlink|runtimeKind) changed/);
  });
});

type RuntimeSample=keyof typeof ORACLE_PROGRAM_SAMPLES;
function runtimeSample(name:RuntimeSample){
  const source=ORACLE_PROGRAM_SAMPLES[name],record=programObservations.samples[name];
  assert.ok(record,'missing pinned sample: '+name);
  const f=programWorkerFixture(source.files,{
    'tsconfig.json':{roots:source.roots,options:record.options,outputs:record.outputs,
      diagnostics:record.diagnostics.map(code=>'error TS'+code+': checked Program observation').join('\n')},
  });
  return {...f,main:source.roots[0]!};
}
function evaluateRuntimeSample(code:string):string{
  const lines:string[]=[];
  runInNewContext(code,{exports:{},console:{log:(...values:unknown[])=>{lines.push(values.join(' '));}}});
  return lines.length?lines.join('\n')+'\n':'';
}

test('the shared runtime emit target lowers decorators and preserves owner field semantics',async()=>{
  for(const [name,expected] of [['undecorated','5\n'],['decorated','10\n']] as const){
    const f=runtimeSample(name);
    try{
      const prepared=await f.worker.prepare(f.request()),stored=f.json(prepared.manifest);
      assert.equal(evaluateRuntimeSample(f.data.read(f.published(prepared,f.main)).toString()),expected);
      assert.equal(stored.groups[0].options.target,13);
      assert.equal(stored.groups[0].options.useDefineForClassFields,true);
      assert.deepEqual(f.finish(prepared),{ready:true});
    }finally{f.worker.close();}
  }
});

test('the runtime target carries default set and define field behavior from each owner',async t=>{
  for(const [target,name,expected,define] of [['ES2021','set-fields','setter 7\n',false],['ES2022','define-fields','',true]] as const)await t.test(target,async()=>{
    const f=runtimeSample(name);
    try{
      const prepared=await f.worker.prepare(f.request()),stored=f.json(prepared.manifest);
      assert.equal(evaluateRuntimeSample(f.data.read(f.published(prepared,f.main)).toString()),expected);
      assert.equal(stored.groups[0].options.target,13);
      assert.equal(stored.groups[0].options.useDefineForClassFields,define);
      assert.deepEqual(f.finish(prepared),{ready:true});
    }finally{f.worker.close();}
  });
});

test('the runtime target preserves an implicit library and module program exactly',async t=>{
  for(const target of ['ESNext',null])await t.test(target??'default',()=>{
    const row=programObservations.defaults.find(item=>item.target===target);
    assert.ok(row?.implicit&&row.explicit&&row.input);
    assert.deepEqual(row.implicit,row.explicit,'the original Program retains its files, diagnostics and emitted output');
    const options=oracleOwner.emitOptions('/output',row.input);
    assert.deepEqual(options.lib,[]);
    assert.equal(options.target,13);
    assert.equal(options.module,row.carried?.module);
  });
});

test('owner target-dependent defaults equal the pinned compiler for every accepted target',()=>{
  assert.deepEqual([...new Set(Object.values(toolchainPin.platforms).map(platform=>platform.version))],[programObservations.typescript],
    'oracle Program observations need regeneration for the pinned TypeScript version');
  for(const row of programObservations.defaults){
    if(row.target==='ES5'){assert.ok(row.removed?.includes(5108));continue;}
    assert.ok(row.input&&row.carried&&row.implicit&&row.explicit,'incomplete target observation: '+row.target);
    const options=oracleOwner.emitOptions('',row.input);
    assert.deepEqual({module:options.module,useDefineForClassFields:options.useDefineForClassFields},row.carried,row.target??'unspecified');
    assert.deepEqual(row.implicit,row.explicit,row.target??'unspecified');
  }
});

test('the pinned runtime syntax covers decorators, resources and RegExp modifiers',async()=>{
  const f=runtimeSample('runtime-syntax'),old=runtimeSample('old-runtime-syntax');
  try{
    const prepared=await f.worker.prepare(f.request());
    assert.equal(evaluateRuntimeSample(f.data.read(f.published(prepared,f.main)).toString()),'[10,true,true,true]\n');
    assert.equal(oracleOwner.ORACLE_RUNTIME_TARGET,13);assert.deepEqual(f.finish(prepared),{ready:true});
    await assert.rejects(old.worker.prepare(old.request()),error=>error instanceof TypeScriptDiagnosticError&&/TS18062/.test(error.message));
  }finally{f.worker.close();old.worker.close();}
});

test('a consulted directory entry invalidates a shared owner emission',()=>{
  const path='/project/src',initial={kind:'entries' as const,path,value:{files:['main.ts'],directories:[]}};
  const f=ownerEmissionObservations([initial]);
  f.run();f.run();f.change({...initial,value:{files:['appeared.txt','main.ts'],directories:[]}});f.run();
  assert.deepEqual(f.calls.map(call=>call.mode),['emit','hit','emit']);
  assert.equal(f.records.length,2);
});
test('a previously missing module invalidates a shared owner emission',()=>{
  const path='/negative/candidate.d.ts',initial={kind:'fileExists' as const,path,value:false};
  const f=ownerEmissionObservations([initial]);
  f.run();f.run();f.change({...initial,value:true});f.run();
  assert.deepEqual(f.calls.map(call=>call.mode),['emit','hit','emit']);
  assert.equal(f.records.length,2);
});

test('plain Node entry qualification follows only captured corpus aliases',()=>{
  const f=executionObservations(),file='/corpus/case.cjs',alias='/project/suite/case.cjs',root='/oracle/tree/application';
  const sha='2'.repeat(64),records=new Map<string,unknown>([
    ['descriptor',{version:1,identity:f.prepared.identity,entry:'/project/tooling/driver.mjs',trees:[{
      root,aliases:[{path:root+'/project/suite',target:root+'/corpus'}],roots:[root],excluded:[],
    }]}],
    ['asset\0'+file,{path:root+file,sha256:sha}],
  ]);
  const io={...f.io,index:()=>records,realpath:()=>assert.fail('plain input qualification consulted a live realpath')};
  assert.throws(()=>oracleExecution(f.prepared,undefined,['/unobserved/case.cjs'],io),/plain Node input has no captured original bytes/);
  for(const source of [file,alias]){
    const execution=oracleExecution(f.prepared,undefined,[source],io);
    try{
      const handoff=JSON.parse(f.text(join(dirname(execution.loaderState),'plain-node-inputs.json')));
      assert.deepEqual(handoff.inputs,[{path:file,sha256:sha}]);
    }finally{closeOracleExecution(execution);}
  }
});

test('the configured web host keeps its cross-project checking and emission context',async()=>{
  const main='src/main.ts',host='runtime/web-platform/host/node-runtime.ts',provider='runtime/ecmascript/main.ts';
  const hostProject='runtime/web-platform/host/tsconfig.json',providerProject='runtime/ecmascript/tsconfig.json';
  const options={rootDir:'/project/runtime/web-platform' as NonNullable<oracleOwner.EmitOptions['rootDir']>};
  const importText='../../ecmascript/main.ts',hostCode='import '+JSON.stringify(importText)+';';
  const f=programWorkerFixture({[main]:'console.log(19);',[host]:hostCode,[provider]:'export {};'},{
    'tsconfig.json':{roots:[main],outputs:[{file:'src/main.js',source:main,text:'console.log(19);'}]},
    [hostProject]:{roots:[host],inputs:[host,provider],options,imports:{[host]:[{text:importText,target:provider}]},
      outputs:[{file:'host/node-runtime.js',source:host,text:hostCode,imports:[importText]}]},
    [providerProject]:{roots:[provider],outputs:[{file:'runtime/ecmascript/main.js',source:provider,text:'export {};'}]},
  });
  try{
    const prepared=await f.worker.prepare(f.request(main,'/out',{preloads:[{entry:f.path(host),project:f.path(hostProject)}]}));
    const stored=f.json(prepared.manifest) as oracleOwner.OracleManifest;
    const group=stored.groups.find(group=>group.project===f.path(hostProject));
    assert.ok(group);assert.equal(group.options.rootDir,options.rootDir);
    assert.ok(stored.groups.some(group=>group.project===f.path(providerProject)));
    assert.equal(f.data.read(f.published(prepared,main)).toString(),'console.log(19);');
    assert.deepEqual(f.finish(prepared),{ready:true});
  }finally{f.worker.close();}
});

test('the exact pinned bootstrap URL keeps its identity when imported again',async t=>{
  const f=hookObservations(),bootstrap=f.io.bootstrapURL;
  assert.ok(bootstrap.startsWith('data:text/javascript,'));
  for(const mode of ['once','duplicate-preload','repeat-import','changed-url'] as const)await t.test(mode,()=>{
    const request=mode==='changed-url'?bootstrap+'#unowned':bootstrap;
    const run=()=>f.hook.resolve(request,f.context(mode==='repeat-import'?f.root+'/app/main.mjs':undefined),
      actual=>({url:actual,format:'module'}));
    if(mode==='changed-url')assert.throws(run,/resolution context was not captured|module URL has no captured owner/);
    else{
      assert.equal(run().url,bootstrap);
      if(mode==='duplicate-preload')assert.equal(run().url,bootstrap);
      assert.deepEqual(f.events,[]);
    }
  });
});

test('a child exiting during evaluation pairs its bootstrap and returns its status',()=>{
  const f=executionObservations(),state=oracleExecution(f.prepared,undefined,[],f.io);
  const line=(status:string,execution?:string)=>JSON.stringify({version:1,status,...(execution?{execution}:{})})+'\n';
  try{
    f.write(state.loaderState,line('ready'));
    for(const code of [1,2,0]){
      const execution='execution-'+code;
      f.append(state.loaderState,line('child-start',execution)+line('child-begin',execution)+line('child-ready',execution));
    }
    const rows=parseOracleLoaderEvents(f.text(state.loaderState));
    assert.deepEqual([...rows.children],[['execution-1','ready'],['execution-2','ready'],['execution-0','ready']]);
    assert.deepEqual(oracleLoaderReady(state),{ready:true});
  }finally{closeOracleExecution(state);}
});

test('child event grammar is identical across JavaScript and native readers',()=>{
  const fixture=executionObservations(),matrix=childEventGrammar;
  assert.equal(matrix.version,1);
  for(const row of matrix.rows){
    const execution=oracleExecution(fixture.prepared,undefined,[],fixture.io);
    try{
      fixture.write(execution.loaderState,row.raw);
      const health=oracleLoaderReady(execution);assert.equal(health.ready,row.ready,row.name);
      assert.equal(oracleLoaderReady(execution),health,'drained result must stay cached: '+row.name);
    }finally{closeOracleExecution(execution);}
  }
});
