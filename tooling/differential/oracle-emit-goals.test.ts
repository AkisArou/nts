import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {dirname,join} from 'node:path';
import {test} from 'node:test';
import {pathToFileURL} from 'node:url';
import {runInNewContext} from 'node:vm';
import {TypeScriptDiagnosticError,type OracleManifest,type OracleOptions,type OraclePrepared,type OracleRuntimeRoute} from './oracle-emit.ts';
import {checkerImportIdentity} from './oracle-filesystem.ts';
import {diagnostics,hookObservations,observed,programAcceptanceObservations} from './oracle-test-observations.ts';
import {oracleBootstrapURL,oracleModuleHooks,validateRuntimeObservations,type NodeResolutionSession} from './oracle-runtime.ts';
import {programWorkerFixture} from './oracle-program-worker-fixture.ts';
import {ORACLE_PROGRAM_SAMPLES} from './oracle-program-case-inputs.ts';
import pinnedPrograms from './oracle-program-observations.json' with {type:'json'};

test("a missing project exit cannot become completed diagnostic attribution in either order",async()=>{
  for(const missingFirst of [false,true]){
    const f=programWorkerFixture({
      'bad/main.ts':"const value:number='wrong'; console.log(value);",
      'clean/main.ts':'console.log(19);',
    },{
      'bad/tsconfig.json':{roots:['bad/main.ts'],outputs:[],diagnostics:'bad/main.ts(1,7): error TS2322: input is not assignable'},
      'clean/tsconfig.json':{roots:['clean/main.ts'],outputs:[{file:'clean/main.js',source:'clean/main.ts',text:'console.log(19);'}]},
    });
    const bad=f.request('bad/main.ts','/bad'),clean=f.request('clean/main.ts','/clean');
    const members=missingFirst?[clean,bad]:[bad,clean];
    try{
      await assert.rejects(f.worker.prepareBatch(members,async(...args)=>{
        const result=await f.run(...args),request=f.json(args[1][2]!);
        if(request.project===f.path('clean/tsconfig.json')){assert.equal(result.status,0);return {...result,status:null};}
        assert.equal(result.status,2);assert.match(result.stdout,/TS2322/);return result;
      }),error=>{
        assert.equal(error instanceof TypeScriptDiagnosticError,false,'an unmeasured project cannot trigger diagnostic-only singleton attribution');
        assert.match(String(error),/not measured.*(?:null|exit status)/is);return true;
      });
      assert.equal(f.data.entries('/bad').some(path=>path.endsWith('/manifest.json')),false);
      assert.equal(f.data.entries('/clean').some(path=>path.endsWith('/manifest.json')),false);
      assert.equal(f.commands.length,2);
    }finally{f.worker.close();}
  }
});

test("a TypeScript diagnostic prevents oracle publication and its clean twin runs",async()=>{
  const f=programWorkerFixture({
    'bad/main.ts':"const value:number='bad'; console.log(value);",
    'clean/main.ts':'const value:number=7; console.log(value);',
  },{
    'bad/tsconfig.json':{roots:['bad/main.ts'],outputs:[],diagnostics:'bad/main.ts(1,7): error TS2322: input is not assignable'},
    'clean/tsconfig.json':{roots:['clean/main.ts'],outputs:[{file:'clean/main.js',source:'clean/main.ts',text:'const value = 7;\nconsole.log(value);\n'}]},
  });
  try{
    await assert.rejects(f.worker.prepare(f.request('bad/main.ts','/bad')),/oracle TypeScript.*TS2322/s);
    assert.equal(f.data.entries('/bad').some(path=>path.endsWith('/manifest.json')),false);
    const prepared=await f.worker.prepare(f.request('clean/main.ts','/clean')),stored=f.json(prepared.manifest);
    const output=join(dirname(prepared.manifest),stored.sources[f.path('clean/main.ts')]);
    assert.equal(f.data.read(output).toString(),'const value = 7;\nconsole.log(value);\n');
    assert.equal(stored.groups[0].compilerStatus,0);
    assert.equal(stored.groups[0].options.noEmitOnError,false);
    assert.equal(stored.groups[0].options.rewriteRelativeImportExtensions,true);
  }finally{f.worker.close();}
});

test("an absolute TypeScript import retains its exact diagnostic obligation until owner output is proved",async()=>{
  const main='src/main.ts',value='src/value.ts',specifier='/project/'+value;
  const source={ [main]:'import {value} from '+JSON.stringify(specifier)+';console.log(value);\n',[value]:'export const value=19;\n' };
  for(const transitive of [false,true]){
    const f=programWorkerFixture(source,{
      'tsconfig.json':{roots:transitive?[main]:[main,value],inputs:[main,value],imports:{[main]:[{text:specifier,target:value}]},
        outputs:[{file:'src/main.js',source:main,text:source[main]!,imports:[specifier]},{file:'src/value.js',source:value,text:source[value]!}]},
    });
    try{
      const [prepared]=await f.worker.prepareBatch([f.request()],async(...args)=>{
        const response=await f.run(...args);assert.equal(response.status,0);
        const record=JSON.parse(response.stdout);
        const file=f.path(main),target=f.path(value),sourceSha256=record.inputHashes.checking[file];
        const relation={file,specifier,target,pos:0,end:specifier.length,sourceSha256};
        const diagnostic={code:2877,category:1,fileName:file,pos:0,end:1,text:'absolute TypeScript import'};
        record.checkerImports=[relation];record.deferredImports=[{file,specifier,target,diagnostic,relationSha256:checkerImportIdentity(relation)}];
        record.proof.afterDiagnostics.semantic=[diagnostic];
        return {...response,stdout:JSON.stringify(record)};
      });
      const result=f.json(join(dirname(prepared.manifest),'program/program-result.json'));
      assert.equal(result.proof.afterDiagnostics.semantic[0].code,2877);
      assert.deepEqual(result.proof.emitDiagnostics,[]);
      assert.equal(result.deferredImports.length,1);assert.equal(result.deferredImports[0].target,f.path(value));
      const manifest=f.json(prepared.manifest) as OracleManifest,owner=manifest.groups[0]!;
      assert.deepEqual(owner.files,(transitive?[main]:[main,value]).map(f.path));
      assert.ok(owner.sourceInventory.some(fact=>fact.path===f.path(value)));
      assert.ok(owner.emitted[f.path(value)]);
      assert.equal(manifest.imports[0]?.target,f.path(value));
      assert.deepEqual(f.finish(prepared),{ready:true});
    }finally{f.worker.close();}
  }
  const relative=programWorkerFixture({[main]:"import {value} from './value.ts';console.log(value);",[value]:source[value]!},{
    'tsconfig.json':{roots:[main,value],imports:{[main]:[{text:'./value.ts',target:value}]},outputs:[
      {file:'src/main.js',source:main,text:"import {value} from './value.js';console.log(value);",imports:['./value.js']},
      {file:'src/value.js',source:value,text:source[value]!},
    ]},
  });
  try{
    const prepared=await relative.worker.prepare(relative.request());
    assert.deepEqual(relative.json(prepared.manifest).imports,[],'ordinary relative emit has no deferred diagnostic');
    assert.deepEqual(relative.finish(prepared),{ready:true});
  }finally{relative.worker.close();}
});

test('an imported non-root requires membership in its nearest owner checked Program',async t=>{
  for(const included of [true,false])await t.test(included?'checked-transitive-target':'absent-from-nearest-owner',async()=>{
    const main='src/main.ts',anchor='dependency/anchor.ts',value='dependency/value.ts',config='dependency/tsconfig.json';
    const f=programWorkerFixture({
      [main]:"import {value} from '../dependency/value.ts';console.log(value);",
      [anchor]:included?"export {value} from './value.js';":'export {};',
      [value]:'export const value=19;',
    },{
      'tsconfig.json':{roots:[main],inputs:[main,value],imports:{[main]:[{text:'../dependency/value.ts',target:value}]},
        outputs:[{file:'src/main.js',source:main,text:"import {value} from '../dependency/value.js';console.log(value);",imports:['../dependency/value.js']}]},
      [config]:{roots:[anchor],inputs:included?[anchor,value]:[anchor],outputs:[
        {file:'dependency/anchor.js',source:anchor,text:'export {};'},
        ...(included?[{file:'dependency/value.js',source:value,text:'export const value=19;'}]:[]),
      ]},
    });
    const project=f.path(config),target=f.path(value),bytes=f.data.read(project);
    try{
      if(!included){
        await assert.rejects(f.worker.prepare(f.request()),error=>{
          assert.match(String(error),/owner closure has no checking input/);assert.ok(String(error).includes(target));return true;
        });
        return;
      }
      const prepared=await f.worker.prepare(f.request()),stored=f.json(prepared.manifest) as OracleManifest;
      const owner=stored.groups.find(group=>group.project===project);assert.ok(owner);
      assert.deepEqual(owner.files,[f.path(anchor)]);
      assert.ok(owner.sourceInventory.some(fact=>fact.path===target));
      assert.ok(owner.emitted[target]);assert.equal(owner.emitted[f.path(anchor)],undefined);
      assert.equal(f.data.read(f.published(prepared,value)).toString(),'export const value=19;');
      assert.deepEqual(f.finish(prepared),{ready:true});
    }finally{f.worker.close();assert.deepEqual(f.data.read(project),bytes);}
  });
});

test("a requested root outside the ordinary project holds without changing that project",async()=>{
  const f=programWorkerFixture({'src/main.ts':'console.log(19);','src/outside.ts':'console.log(23);'},{
    'tsconfig.json':{roots:['src/main.ts'],outputs:[{file:'src/main.js',source:'src/main.ts',text:'console.log(19);'}]},
  });
  const bytes=f.data.read(f.path('tsconfig.json'));
  try{
    const before=await f.worker.prepare(f.request());
    assert.equal(f.json(before.manifest).groups[0].files[0],f.path('src/main.ts'));
    await assert.rejects(f.worker.prepare(f.request('src/outside.ts','/outside')),/not an ordinary root/);
    assert.deepEqual(f.data.read(f.path('tsconfig.json')),bytes);
    assert.ok(!f.data.entries('/outside').some(path=>path.endsWith('/manifest.json')));
    assert.equal(f.commands.length,1);
  }finally{f.worker.close();}
});

test("outside-config inputs preserve diagnostic parity and explicit root constraints",async()=>{
  const main='app/main.ts',value='shared/value.ts';
  for(const explicit of [false,true]){
    const diagnostic=explicit?'main.ts(1,21): error TS6059: File is not under rootDir /project/app':'';
    const f=programWorkerFixture({
      [main]:"import {value} from '../shared/value.ts';console.log(value);",
      [value]:'export const value=19;',
    },{
      'app/tsconfig.json':{roots:[main],inputs:[main,value],diagnostics:diagnostic,imports:{[main]:[{text:'../shared/value.ts',target:value}]},
        outputs:[{file:'app/main.js',source:main,text:"import {value} from '../shared/value.js';console.log(value);",imports:['../shared/value.js']}]},
      'tsconfig.json':{roots:[value],outputs:[{file:'shared/value.js',source:value,text:'export const value=19;'}]},
    });
    const reference={status:explicit?2:0,diagnostics:diagnostic},project=f.path('app/tsconfig.json');
    let result:Awaited<ReturnType<typeof f.run>>|undefined,completed=false;
    try{
      try{
        await f.worker.prepareBatch([f.request(main,'/out',{project})],async(...args)=>{
          const run=await f.run(...args);if(f.json(args[1][2]!).project===project)result=run;return run;
        });
        completed=true;
      }catch(error){assert.match(String(error),/TS6059/);}
      assert.ok(result);assert.equal(result.status,reference.status);
      const actual=JSON.parse(result.stdout).diagnostics;
      assert.equal(actual,reference.diagnostics);
      assert.deepEqual(diagnostics(actual,dirname(project)),diagnostics(reference.diagnostics,dirname(project)));
      assert.equal(completed,!explicit);
    }finally{f.worker.close();}
  }
});

test("the source-owned host project has the original compiler's complete diagnostics",async()=>{
  const source='tooling/conformance/node-preloads.ts',config='tooling/conformance/tsconfig.json';
  const f=programWorkerFixture({[source]:'export {};'},{
    [config]:{roots:[source],outputs:[{file:'tooling/conformance/node-preloads.js',source,text:'export {};'}]},
  });
  const project=f.path(config),entry=f.path(source);
  let reply:Awaited<ReturnType<typeof f.run>>|undefined;
  try{
    const [prepared]=await f.worker.prepareBatch([f.request(source,'/compiled',{project})],async(...args)=>reply=await f.run(...args));
    assert.ok(reply);assert.equal(reply.status,0);assert.equal(JSON.parse(reply.stdout).diagnostics,'');
    assert.deepEqual(diagnostics(reply.stdout,dirname(project)),[]);
    const stored=f.json(prepared.manifest);
    assert.equal(stored.groups[0].project,project);assert.ok(stored.inputs[project]);assert.ok(stored.sources[entry]);
  }finally{f.worker.close();}
});

test("the actual outcome consumer's preload roots emit and retain exception reporting",async()=>{
  const main='src/main.ts',preload='tooling/conformance/outcomes-node-preload.ts',project='tooling/conformance/tsconfig.json';
  const body="throw new RangeError('owner control');";
  const f=programWorkerFixture({[main]:body,[preload]:'export {};'},{
    'tsconfig.json':{roots:[main],outputs:[{file:'src/main.js',source:main,text:body}]},
    [project]:{roots:[preload],outputs:[{file:'tooling/conformance/outcomes-node-preload.js',source:preload,text:'export {};'}]},
  });
  try{
    const prepared=await f.worker.prepare(f.request(main,'/emitted',{preloads:[{entry:f.path(preload),project:f.path(project)}]}));
    const result=f.json(prepared.manifest) as OracleManifest;
    assert.deepEqual(result.preloads,[f.path(preload)]);
    assert.ok(result.sources[f.path(preload)]);
    const emitted=f.data.read(f.published(prepared,main)).toString();
    assert.throws(()=>runInNewContext(emitted),/RangeError: owner control/);
    assert.deepEqual(f.finish(prepared),{ready:true});
  }finally{f.worker.close();}
});

const sourceMap=(source:string,sourceRoot='')=>JSON.stringify({
  version:3,file:'main.js',sourceRoot,sources:[source],names:[],mappings:'AAAA',
  sourcesContent:['const error=new Error("owner-map");'],
});
const inlineMap=(map:string)=>'data:application/json;base64,'+Buffer.from(map).toString('base64');
const withMap=(code:string,reference:string)=>code+'\n//# sourceMappingURL='+reference+'\n';

test('owner map choices are preserved without automatic compiler maps',async t=>{
  const authored=inlineMap(sourceMap('file:///authored/source.ts'));
  for(const [name,options,kind] of [
    ['disabled',{sourceMap:false,inlineSourceMap:false},'none'],
    ['external',{sourceMap:true,inlineSourceMap:false},'file'],
    ['inline',{sourceMap:false,inlineSourceMap:true},'inline'],
    ['authored-url',{sourceMap:false,inlineSourceMap:false},'none'],
  ] as const)await t.test(name,async()=>{
    const main='src/main.ts',code='const error=new Error("owner-map");console.log(error.message);';
    const reference=name==='authored-url'?authored:name==='inline'?inlineMap(sourceMap('/project/src/main.ts')):'main.js.map';
    const emitted=name==='disabled'?code:withMap(code,reference);
    const f=programWorkerFixture({[main]:name==='authored-url'?emitted:code},{
      'tsconfig.json':{roots:[main],options,outputs:[
        {file:'src/main.js',source:main,text:emitted},
        ...(name==='external'?[{file:'src/main.js.map',source:main,text:sourceMap('/project/src/main.ts')}]:[]),
      ]},
    });
    try{
      const [prepared]=await f.worker.prepareBatch([f.request()],f.run);
      const stored=f.json(prepared.manifest) as OracleManifest,group=stored.groups[0]!;
      const output=group.emitted[f.path(main)]!,bytes=f.data.read(join(dirname(prepared.manifest),group.output,output)).toString();
      if(name==='authored-url')assert.equal(bytes,emitted);
      assert.equal(group.options.sourceMap,options.sourceMap,name);assert.equal(group.options.inlineSourceMap,options.inlineSourceMap,name);
      assert.equal(group.maps[output]?.kind,kind,name);
      if(name==='disabled'){assert.doesNotMatch(bytes,/sourceMappingURL=/);assert.equal(group.compilerOutputs.some(file=>file.endsWith('.map')),false);}
      assert.deepEqual(f.finish(prepared),{ready:true});
    }finally{f.worker.close();}
  });
});

test("project map shapes keep diagnostic parity and stock Node stack presentation",async()=>{
  const main='src/main.ts',code='const error=new Error("mapped");console.log(error.message);';
  for(const [name,options] of [
    ['none',{}],['sourceMap',{sourceMap:true}],['mapRoot',{sourceMap:true,mapRoot:'/external'}],
    ['sourceRoot',{sourceMap:true,sourceRoot:'file:///virtual-source/'}],['inline',{inlineSourceMap:true}],
  ] as const){
    const map=sourceMap(name==='sourceRoot'?'main.ts':'/project/src/main.ts',name==='sourceRoot'?'file:///virtual-source/':'');
    const expected=name==='sourceRoot'?'file:///virtual-source/main.ts':'file:///project/src/main.ts';
    const reference=name==='inline'?inlineMap(map):name==='mapRoot'?'/external/main.js.map':'main.js.map';
    const f=programWorkerFixture({[main]:code},{
      'tsconfig.json':{roots:[main],options,outputs:[
        {file:'src/main.js',source:main,text:name==='none'?code:withMap(code,reference)},
        ...(['sourceMap','sourceRoot'].includes(name)?[{file:'src/main.js.map',source:main,text:map}]:[]),
      ]},
    });
    if(name==='mapRoot')f.data.write('/external/main.js.map',map);
    try{
      let measured:Awaited<ReturnType<typeof f.run>>|undefined;
      const [prepared]=await f.worker.prepareBatch([f.request()],async(...args)=>measured=await f.run(...args));
      assert.ok(measured);assert.equal(measured.status,0,name);assert.deepEqual(diagnostics(measured.stdout,f.root),[]);
      const stored=f.json(prepared.manifest) as OracleManifest,group=stored.groups[0]!;
      assert.equal(group.options.sourceMap,Reflect.get(options,'sourceMap'),name);
      assert.equal(group.options.inlineSourceMap,Reflect.get(options,'inlineSourceMap'),name);
      const emitted=f.data.read(f.published(prepared,main)).toString();
      if(name==='none')assert.equal(emitted,code);
      else if(name==='inline'){
        const encoded=emitted.trimEnd().split('base64,').at(-1)!;
        assert.deepEqual(JSON.parse(Buffer.from(encoded,'base64').toString()).sources,[expected]);
      }else{
        const mapped=f.data.read(f.published(prepared,main)+'.oracle.map');
        assert.deepEqual(JSON.parse(mapped.toString()).sources,[expected],name);
        assert.match(emitted,/sourceMappingURL=main\.js\.oracle\.map/);
      }
    }finally{f.worker.close();}
  }
});

test('raw owner output preserves module and untyped CommonJS package formats',async t=>{
  for(const module of [true,false])await t.test(module?'module-package':'untyped-commonjs-package',async()=>{
    const packageBytes=JSON.stringify(module?{name:'owner-format-control',type:'module'}:{name:'owner-format-control'})+'\n';
    const main='src/main.ts',code='console.log(typeof module==="object");';
    const f=programWorkerFixture({[main]:code,'package.json':packageBytes},{
      'tsconfig.json':{roots:[main],options:{sourceMap:true},outputs:[
        {file:'src/main.js',source:main,text:withMap(code,'main.js.map')},
        {file:'src/main.js.map',source:main,text:sourceMap('/project/src/main.ts')},
      ]},
    });
    try{
      const [prepared]=await f.worker.prepareBatch([f.request()],f.run);
      const index=f.json(join(dirname(prepared.manifest),'source-index.json'));
      assert.equal(Object.hasOwn(JSON.parse(packageBytes),'type'),module);
      assert.equal(f.data.read(join(dirname(prepared.manifest),index.trees[0].root,f.root.slice(1),'package.json')).toString(),packageBytes);
      const published=f.published(prepared,main);
      assert.match(f.data.read(published).toString(),/typeof module/);
      assert.deepEqual(JSON.parse(f.data.read(published+'.oracle.map').toString()).sources,['file:///project/src/main.ts']);
      assert.deepEqual(f.finish(prepared),{ready:true});
    }finally{f.worker.close();}
  });
});

for(const present of [true,false])test('actual source-map URL inputs revalidate their precise '+(present?'files':'absence'),async()=>{
  const main='src/main.ts',code='console.log(new Error("mapped").message);',mapFile='/external/main.js.map';
  const f=programWorkerFixture({[main]:code},{
    'tsconfig.json':{roots:[main],options:{sourceMap:true,mapRoot:'/external'},outputs:[{file:'src/main.js',source:main,text:withMap(code,mapFile)}]},
  });
  const content=(name:string)=>sourceMap(name+'.ts','file:///virtual-source/');
  try{
    for(const captured of [true,false]){
      if(present)f.data.write(mapFile,content('before'));else f.data.remove(mapFile);
      const digest=present?createHash('sha256').update(f.data.read(mapFile)).digest('hex'):null;
      const declarations:OracleOptions['declarations']=captured?{
        descriptor:{purpose:'actual-source-map-control'},files:digest?{[mapFile]:digest}:{},absent:present?[]:[mapFile],
        observations:[{kind:'fileExists',path:mapFile,value:present},{kind:'file',path:mapFile,value:digest}],
      }:undefined;
      const control=await f.worker.prepare(f.request(main,'/control',{declarations}));
      assert.deepEqual(f.finish(control),{ready:true});
      const subject=await f.worker.prepare(f.request(main,'/subject',{declarations}));
      const before=f.published(subject,main)+'.oracle.map';
      if(present)assert.deepEqual(JSON.parse(f.data.read(before).toString()).sources,['file:///virtual-source/before.ts']);
      else assert.equal(f.data.exists(before),false);
      f.data.write(mapFile,content('after'));
      if(present)assert.deepEqual(JSON.parse(f.data.read(before).toString()).sources,['file:///virtual-source/before.ts']);
      else assert.equal(f.data.exists(before),false);
      const final=f.finish(subject);assert.equal(final.ready,false);
      if(!final.ready)assert.ok(final.why.includes(mapFile),final.why);
    }
  }finally{f.worker.close();}
});

test("actual output inventory rejects missing and unowned executable outputs",async()=>{
  for(const mutation of ['missing','unowned']){
    const f=programWorkerFixture({'src/main.ts':'console.log(19);'},{
      'tsconfig.json':{roots:['src/main.ts'],outputs:[{file:'src/main.js',source:'src/main.ts',text:'console.log(19);'}]},
    });
    try{
      const [control]=await f.worker.prepareBatch([f.request('src/main.ts','/control')],f.run);
      assert.equal(f.data.read(f.published(control,'src/main.ts')).toString(),'console.log(19);');
      await assert.rejects(f.worker.prepareBatch([f.request('src/main.ts','/subject')],async(...args)=>{
        const result=await f.run(...args);assert.equal(result.status,0);
        const record=JSON.parse(result.stdout);
        if(mutation==='missing')record.outputs=[];
        else record.outputs.push({path:join(record.options.outDir,'unowned.js'),text:'console.log(23);'});
        return {...result,stdout:JSON.stringify(record)+'\n'};
      }),mutation==='missing'?/did not emit/:/no captured source owner/);
      assert.equal(f.data.entries('/subject').some(path=>path.endsWith('/manifest.json')),false);
    }finally{f.worker.close();}
  }
});

type ProgramSample=keyof typeof ORACLE_PROGRAM_SAMPLES;
function pinnedProgramFixture(name:ProgramSample){
  const sample=ORACLE_PROGRAM_SAMPLES[name],record=pinnedPrograms.samples[name];
  assert.ok(record,'missing pinned Program observation: '+name);
  const main=sample.roots[0]!,value=sample.roots[1]!,extension=main.slice(main.lastIndexOf('.'));
  const types=name==='preserve-types'?[{text:'./types.ts',target:value,runtime:false}]:[];
  const imports=name.startsWith('preserve-')?types:[{text:'./value'+extension,target:value}];
  const f=programWorkerFixture(sample.files,{
    'tsconfig.json':{roots:sample.roots,options:record.options,outputs:record.outputs,imports:{[main]:imports}},
  });
  return {...f,main,value};
}

test("valid strict emit rewrites relative TypeScript imports to JavaScript",async()=>{
  const f=pinnedProgramFixture('strict-rewrite');
  try{
    const prepared=await f.worker.prepare(f.request()),body=f.data.read(f.published(prepared,f.main)).toString();
    assert.match(body,/\.\/value\.js/);assert.doesNotMatch(body,/from ['"]\.\/value\.ts['"]/);
    assert.match(f.data.read(f.published(prepared,f.value)).toString(),/export const value = 17/);
    assert.deepEqual(f.finish(prepared),{ready:true});
  }finally{f.worker.close();}
});

test('one application tree owns runtime code, data and relative links independently of their origin',async()=>{
  const main='src/main.ts',driver='tooling/driver.cjs',suite='/suite',caseFile=suite+'/case.cjs';
  const body='console.log(19);',replacement='console.log(23);';
  const f=programWorkerFixture({
    [main]:'export const value:number=19;',
    [driver]:"const fs=require('node:fs');require(process.argv[2]);console.log(fs.readFileSync(process.argv[3],'utf8'));console.log(fs.readlinkSync(process.argv[4]));",
    'observed-original.js':body,'observed-replacement.js':replacement,
  },{
    'src/tsconfig.json':{roots:[main],outputs:[{file:'src/main.js',source:main,text:'export const value=19;'}]},
  });
  f.data.write(caseFile,body);f.data.write(suite+'/data.txt','captured');f.data.link('data.txt',suite+'/link');
  f.data.link(suite,f.path('suite'));
  const request=(directory:string)=>f.request(driver,directory,{project:null,preloads:[{entry:f.path(main),project:f.path('src/tsconfig.json')}],runtimeRoots:[f.path('suite')]});
  const rootOf=(prepared:OraclePrepared)=>join(dirname(prepared.manifest),'tree/application');
  const captured=(prepared:OraclePrepared)=>join(rootOf(prepared),'suite');
  try{
    const prepared=await f.worker.prepare(request('/captured')),root=captured(prepared);
    const index=f.json(join(dirname(prepared.manifest),'source-index.json'));
    assert.equal(index.trees.filter((tree:{root:string})=>tree.root==='tree/application').length,1);
    assert.ok(f.json(prepared.manifest).inputs[caseFile]);
    assert.equal(f.data.read(join(root,'case.cjs')).toString(),body);
    assert.equal(f.data.read(join(root,'data.txt')).toString(),'captured');
    assert.equal(f.data.linkText(join(root,'link')),'data.txt');
    f.data.write(caseFile,replacement);
    assert.equal(f.data.read(join(root,'case.cjs')).toString(),body);
    const final=f.finish(prepared);assert.equal(final.ready,false);if(!final.ready)assert.match(final.why,/filesystem file changed/);
    const fresh=await f.worker.prepare(request('/fresh')),newRoot=captured(fresh);
    assert.equal(f.data.read(join(newRoot,'case.cjs')).toString(),replacement);
    const link=join(newRoot,'link');
    f.data.link(suite+'/data.txt',link);
    assert.throws(()=>validateRuntimeObservations([{kind:'readlink',path:link,value:'data.txt'}],(_kind,path)=>f.data.linkText(path),()=>0),/filesystem readlink changed/);
    assert.equal(f.data.read(join(newRoot,'data.txt')).toString(),'captured');
    f.data.link(suite+'/data.txt',suite+'/absolute');
    await assert.rejects(f.worker.prepare(request('/unsafe')),/runtime asset has an absolute symlink/);
  }finally{f.worker.close();}
});

test('a new package inside the captured runtime tree cannot change a prepared module goal',()=>{
  const f=hookObservations(),source='/app/main.ts',file=f.root+'/app/main.js';
  f.file(file,'console.log(this===undefined);');
  const context={parentURL:undefined,conditions:['node','import'],importAttributes:{}};
  const resolution=observed<NodeResolutionSession>('Node resolution session',{conditions:{esm:context.conditions,cjs:['node','require']}});
  const saved={url:pathToFileURL(file).href,format:'commonjs'};
  f.entries.set('entry',saved);
  const hooks=oracleModuleHooks({...f.io,descriptor:{entry:source,resolution}});
  const run=()=>hooks.resolve(pathToFileURL(source).href,context,()=>assert.fail('prepared format reached live Node'));
  assert.deepEqual(run(),{...saved,shortCircuit:true});
  const nearer=f.root+'/app/package.json';f.currentBytes.set(nearer,Buffer.from('{"type":"module"}'));
  assert.deepEqual(run(),{...saved,shortCircuit:true});
  assert.deepEqual(f.events,[]);
});

test('repeated bootstrap accepts only exact identity-bound tooling files',()=>{
  const f=hookObservations(),file='/session/assets/oracle-loader.ts',compiled='/session/assets/oracle-loader.mjs';
  const bytes=Buffer.from('export {};'),digest=createHash('sha256').update(bytes).digest('hex');
  const files=new Map([[file,digest],[compiled,digest]]);
  const bootstrap=(url:string|URL)=>oracleBootstrapURL(url,files,()=>bytes,f.io.instrument);
  const hooks=oracleModuleHooks({...f.io,bootstrap});
  const url=pathToFileURL(file).href,resolved=pathToFileURL(compiled).href,context=f.context(f.root+'/app/main.mjs');
  for(let repeat=0;repeat<2;repeat++)assert.equal(hooks.resolve(url,context,specifier=>{
    assert.equal(specifier,resolved);return {url:resolved,format:'module'};
  }).url,resolved);
  for(const unowned of [pathToFileURL('/session/assets/unowned.ts').href,url+'?again=1'])
    assert.throws(()=>hooks.resolve(unowned,context,()=>assert.fail('unowned bootstrap reached Node')),/was not prepared|not captured/);
});

test("a zero compiler status cannot hide a diagnostic",()=>{
  const f=programAcceptanceObservations('console.log(7);\n');
  assert.equal(f.accept().diagnostics,'');
  const record={...f.compile,diagnostics:'error TS9999: diagnostic status mismatch\n'};
  assert.throws(()=>f.accept(record,0),/oracle public emit was not measured: 0;.*TS9999/s);
});

function executeCommonJS(code:string,dependencies:ReadonlyMap<string,string>=new Map()):string[]{
  const lines:string[]=[];
  const module={exports:{}};
  const context={console:{log:(...values:unknown[])=>{lines.push(values.join(' '));}}};
  const execute=(text:string,exports:object)=>{
    const evaluate=runInNewContext('(function (exports,require,module) { '+text+'\n})',context);
    evaluate.call(exports,exports,(name:string)=>{
      const target=dependencies.get(name);
      assert.notEqual(target,undefined,'unexpected CommonJS dependency: '+name);
      const value={};execute(target!,value);return value;
    },module);
  };
  execute(code,module.exports);
  return lines;
}

test("rewritten mts and cts imports retain their module goals and governed CJS holds",async()=>{
  for(const extension of ['mts','cts']){
    const f=pinnedProgramFixture(extension==='mts'?'mts-import':'cts-import');
    try{
      const prepared=await f.worker.prepare(f.request(f.main));
      const code=f.data.read(f.published(prepared,f.main)).toString(),provider=f.published(prepared,f.value);
      const target=f.data.read(provider).toString();
      if(extension==='mts'){
        assert.match(code,/from ['"]\.\/value\.mjs['"]/);assert.match(target,/export const value = 19/);
        assert.ok(provider.endsWith('.mjs'));
      }else{
        assert.deepEqual(executeCommonJS(code,new Map([['./value.cjs',target]])),['19']);
        assert.ok(provider.endsWith('.cjs'));
        const hook=hookObservations();
        assert.throws(()=>hook.hook.resolve('./value.cjs',hook.context(hook.root+'/app/main.cjs',['node','require']),
          ()=>assert.fail('unproved CommonJS relative lookup')),/unproved CommonJS route: \.\/value\.cjs/);
      }
      assert.deepEqual(f.finish(prepared),{ready:true});
    }finally{f.worker.close();}
  }
});

test("NodeNext TS imports preserve the package-type-only module goal",async()=>{
  for(const type of ['commonjs','module'] as const){
    const f=pinnedProgramFixture(type==='commonjs'?'nodenext-commonjs':'nodenext-module');
    try{
      const prepared=await f.worker.prepare(f.request()),directory=dirname(prepared.manifest);
      const index=f.json(join(directory,'source-index.json'));
      assert.ok(index.files.every((item:OracleRuntimeRoute)=>!('format' in item)&&!('decision' in item)));
      const pkg=join(directory,index.trees[0].root,f.root.slice(1),'package.json');
      assert.equal(f.data.read(pkg).toString(),JSON.stringify({type}));
      const body=f.data.read(f.published(prepared,f.main)).toString(),provider=f.data.read(f.published(prepared,f.value)).toString();
      if(type==='commonjs'){
        assert.deepEqual(executeCommonJS(body,new Map([['./value.js',provider]])),['19']);
        const hook=hookObservations();
        assert.throws(()=>hook.hook.resolve('./value.js',hook.context(hook.root+'/app/main.js',['node','require']),
          ()=>assert.fail('governed CJS lookup must hold before the Node result')),/unproved CommonJS route: \.\/value\.js/);
      }else{
        assert.match(body,/from ['"]\.\/value\.js['"]/);
        assert.match(provider,/export const value = 19/);
      }
    }finally{f.worker.close();}
  }
});

test("Preserve type-only imports keep the emitted JavaScript goal",async()=>{
  for(const name of ['preserve-types','preserve-script'] as const){
    const f=pinnedProgramFixture(name);
    try{
      const prepared=await f.worker.prepare(f.request()),body=f.data.read(f.published(prepared,f.main)).toString();
      assert.doesNotMatch(body,/import|export/);
      assert.deepEqual(executeCommonJS(body),['false']);
      const manifest=f.json(prepared.manifest) as OracleManifest;
      assert.equal(manifest.groups[0]?.options.module,200);
      assert.equal(manifest.sources[f.path('src/types.ts')],undefined);
      assert.deepEqual(f.finish(prepared),{ready:true});
    }finally{f.worker.close();}
  }
});
