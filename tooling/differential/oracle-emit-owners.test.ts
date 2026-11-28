import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {dirname,join,relative} from 'node:path';
import {test} from 'node:test';
import {pathToFileURL} from 'node:url';
import {runInNewContext} from 'node:vm';
import {
  ORACLE_EMIT_OPTIONS,OracleWorker,ownerRunScope,
  type OracleManifest,type OraclePrepared,type OracleRuntimeRoute,type ProgramEmission,
} from './oracle-emit.ts';
import {checkerImportIdentity} from './oracle-filesystem.ts';
import {
  oracleCapturedRuntimeFile,oracleModuleProducerSource,oracleRuntimeQueryFacts,validateRuntimeObservations,verifiedOwnerImportRoutes,
} from './oracle-runtime.ts';
import {ownerEmissionCalls} from '../gate/owner-emission-calls.ts';
import {outcomeBindingPath} from '../conformance/outcomes-project.ts';
import {programWorkerFixture} from './oracle-program-worker-fixture.ts';
import {hookObservations,ownerEmissionObservations,programAcceptanceObservations} from './oracle-test-observations.ts';

const hash=(bytes:string|Buffer)=>createHash('sha256').update(bytes).digest('hex');
const main='src/main.ts',mainJS='src/main.js';
const value='dependency/value.ts',valueJS='dependency/value.js',config='dependency/tsconfig.json';
const sample='console.log(19);';
const simpleProgram=(body=sample)=>({roots:[main],outputs:[{file:mainJS,source:main,text:body}]});

test('an unsealed image refuses before publishing a consumer directory or starting a producer',()=>{
  const f=programWorkerFixture({[main]:sample},{'tsconfig.json':simpleProgram()});
  try{
    for(const raw of [undefined,JSON.stringify({version:1})]){
      const io={...f.io,environment:()=>({NTS_ORACLE_DEPENDENCIES:raw}),sealReady:()=>null,
        open:()=>assert.fail('unsealed capability reached worker acquisition')};
      assert.throws(()=>new OracleWorker('/unprepared','/typescript',[],73,io),/image is unprepared; run node tooling\/gate\/inner.ts --no-agree or the gate route/);
      assert.equal(f.data.exists('/unprepared'),false);
      assert.deepEqual(f.commands,[]);
    }
    const worker=new OracleWorker('/ready','/typescript',[],73,f.io);
    assert.equal(f.data.exists('/ready'),true);worker.close();
  }finally{f.worker.close();}
});

test('owner runtime capture follows imports without visiting unrelated package trees',async()=>{
  const dependency='src/dependency.mjs',unrelated='unrelated/poison.mjs',foreign='foreign/index.mjs';
  const code="import {value} from './dependency.mjs';console.log(value);";
  const f=programWorkerFixture({[main]:code,[dependency]:'export const value=19;',[unrelated]:'throw Error("unrelated");',[foreign]:'throw Error("foreign");'},{
    'tsconfig.json':{...simpleProgram(code),inputs:[main,dependency],imports:{[main]:[{text:'./dependency.mjs',target:dependency}]}},
  });
  f.data.link(f.path('foreign'),f.path('unrelated/node_modules/stale'));
  try{
    const prepared=await f.worker.prepare(f.request()),manifest=f.json(prepared.manifest) as OracleManifest;
    assert.ok(manifest.inputs[f.path(dependency)]);
    assert.ok(!Object.keys(manifest.inputs).some(path=>path.startsWith(f.path('unrelated')+'/')||path.startsWith(f.path('foreign')+'/')));
    assert.ok(!manifest.observations.some(fact=>fact.path.startsWith(f.path('unrelated')+'/')));
    const hook=hookObservations();
    assert.throws(()=>hook.hook.resolve('../unrelated/poison.mjs',hook.context(),()=>assert.fail('uncaptured module reached Node')),/resolution context was not captured/);
    assert.deepEqual(f.finish(prepared),{ready:true});
  }finally{f.worker.close();}
});

test('declared runtime files do not implicitly capture their project directory',async()=>{
  const driver='tooling/driver.mjs',helper='tooling/helper.mjs';
  const f=programWorkerFixture({[driver]:"import {value} from './helper.mjs';console.log(value);",[helper]:'export const value=23;',
    'tooling/stale/node_modules/unused/index.js':'throw Error("unrelated");'}, {});
  try{
    const prepared=await f.worker.prepare(f.request(driver,'/output',{project:null,runtimeRoots:[driver,helper].map(f.path)}));
    const manifest=f.json(prepared.manifest) as OracleManifest;
    assert.ok(manifest.inputs[f.path(driver)]);assert.ok(manifest.inputs[f.path(helper)]);
    assert.ok(!manifest.observations.some(fact=>fact.path.startsWith(f.path('tooling/stale')+'/')));
    assert.deepEqual(f.finish(prepared),{ready:true});
  }finally{f.worker.close();}
});

test('runtime package capture includes the reached package without unrelated installed siblings',async()=>{
  const code="import {value} from 'kept';console.log(value);",entry='node_modules/kept/index.js';
  const f=programWorkerFixture({[main]:code,[entry]:'export const value=31;','node_modules/kept/package.json':'{"type":"module","main":"index.js"}',
    'outside/index.mjs':'throw Error("unrelated");'},{
    'tsconfig.json':{...simpleProgram(code),imports:{[main]:[{text:'kept',target:entry}]}},
  });
  f.data.link(f.path('outside'),f.path('node_modules/stale'));
  try{
    const prepared=await f.worker.prepare(f.request()),manifest=f.json(prepared.manifest) as OracleManifest;
    assert.ok(manifest.inputs[f.path(entry)]);
    assert.ok(!manifest.observations.some(fact=>fact.path===f.path('node_modules/stale')||fact.path.startsWith(f.path('outside')+'/')));
    assert.deepEqual(f.finish(prepared),{ready:true});
  }finally{f.worker.close();}
});

type SourceEdge={file:string;imports:{text:string;pos:number;end:number;resolved:{resolvedFileName:string}|null}[]};
type Proof={beforeEdges:SourceEdge[];afterDiagnostics:{semantic:ProgramEmission['deferredImports'][number]['diagnostic'][]}};
function deferredOwnerReply(f:ReturnType<typeof programWorkerFixture>){
  return async(...args:Parameters<typeof f.run>)=>{
    const reply=await f.run(...args),record=JSON.parse(reply.stdout) as ProgramEmission,proof=record.proof as Proof;
    for(const edge of proof.beforeEdges)for(const item of edge.imports){
      if(!item.resolved||!item.text.startsWith('mapped/'))continue;
      const relation={file:edge.file,specifier:item.text,pos:item.pos,end:item.end,target:item.resolved.resolvedFileName,
        sourceSha256:record.inputHashes.checking[edge.file]!};
      const diagnostic={code:2877,category:1,fileName:edge.file,pos:item.pos,end:item.end,text:'TypeScript package runtime import'} as ProgramEmission['deferredImports'][number]['diagnostic'];
      record.checkerImports.push(relation);proof.afterDiagnostics.semantic.push(diagnostic);
      record.deferredImports.push({file:edge.file,specifier:item.text,target:relation.target,diagnostic,relationSha256:checkerImportIdentity(relation)});
    }
    return {...reply,stdout:JSON.stringify(record)};
  };
}

test('package TypeScript imports require an exact owner-emitted resolution',async t=>{
  for(const kind of ['relative','package','unchecked','root-owner','two-owner'] as const)await t.test(kind,async()=>{
    const specifier=kind==='relative'||kind==='two-owner'?'../dependency/value.ts':'mapped/value.ts';
    const code='import {value} from '+JSON.stringify(specifier)+';console.log(value);';
    const anchor='dependency/anchor.ts',body='export const value=19;';
    const distinct=kind!=='root-owner',unchecked=kind==='unchecked',twoOwners=kind==='two-owner';
    const fields='const seen=[];class Base {} Object.defineProperty(Base.prototype,"item",{set(value){seen.push(value);}});';
    const result='new Derived();const value=seen.length===1?19:23;';
    const definition=fields+'class Derived extends Base{item=7;}'+result;
    const assignment=fields+'class Derived extends Base{constructor(){super();this.item=7;}}'+result;
    const rootOutput=twoOwners?definition:body,dependencyOutput=twoOwners?assignment:body;
    const project={roots:[main],inputs:[main,value],imports:{[main]:[{text:specifier,target:value}]},outputs:[
      {file:mainJS,source:main,text:code},...(!distinct||twoOwners?[{file:valueJS,source:value,text:rootOutput}]:[]),
    ]};
    const f=programWorkerFixture({[main]:code,[value]:rootOutput,[anchor]:'export {};'},{
      'tsconfig.json':project,
      ...(distinct?{[config]:{roots:unchecked?[anchor]:[value],
        outputs:unchecked?[{file:'dependency/anchor.js',source:anchor,text:'export {};'}]:[{file:valueJS,source:value,text:dependencyOutput}]}}:{}),
    });
    try{
      const prepare=()=>f.worker.prepareBatch([f.request()],deferredOwnerReply(f));
      if(unchecked){
        await assert.rejects(prepare,error=>{assert.match(String(error),/owner closure has no checking input/);assert.ok(String(error).includes(f.path(value)));return true;});
      }else {
        const [prepared]=await prepare(),manifest=f.json(prepared.manifest) as OracleManifest;
        const owner=manifest.groups.find(group=>group.emitted[f.path(value)]);assert.ok(owner);
        assert.equal(owner.project,f.path(distinct?config:'tsconfig.json'));
        const output=f.data.read(f.published(prepared,value)).toString();
        assert.equal(output,dependencyOutput);
        if(twoOwners){
          assert.equal(runInNewContext(rootOutput+'\nvalue;'),23,'the competing root emit uses define semantics');
          assert.equal(runInNewContext(output+'\nvalue;'),19,'the published owner emit invokes the setter');
        }
        if(kind==='root-owner'){
          assert.equal(f.data.exists(f.path(config)),false);
          assert.equal(owner.files.includes(f.path(value)),false);
          assert.ok(owner.sourceInventory.some(fact=>fact.path===f.path(value)));
          assert.equal(manifest.groups.length,1);
        }
        if(kind==='package'||twoOwners){
          const index=f.json(join(dirname(prepared.manifest),'source-index.json')) as {files:OracleRuntimeRoute[]};
          const routes=new Map(index.files.map(route=>[route.source,route]));
          assert.equal(relative(dirname(routes.get(f.path(main))!.execution),routes.get(f.path(value))!.execution),'../dependency/value.js');
        }
        if(specifier.startsWith('mapped/'))assert.equal(manifest.imports[0]?.target,f.path(value));
        assert.deepEqual(f.finish(prepared),{ready:true});
      }
    }finally{f.worker.close();}
  });
});

function configModuleFixture(overlayFile:string,target:string,original:string){
  const entry='src/main.mts',specifier='../'+target;
  const body="import data from "+JSON.stringify(specifier)+" with {type:'json'};console.log(data.compilerOptions);";
  const f=programWorkerFixture({[entry]:body,[overlayFile]:original,[target]:original},{
    'tsconfig.json':{roots:[entry],inputs:[entry,target],probes:overlayFile===target?[]:[overlayFile],
      imports:{[entry]:[{text:specifier,target}]},
      outputs:[{file:'src/main.mjs',source:entry,text:body},{file:target,source:target,text:original}]},
  });
  const prepare=async(directory:string,mutate:(reply:ProgramEmission)=>void)=>{
    const [prepared]=await f.worker.prepareBatch([f.request(entry,directory)],async(...args)=>{
      const run=await f.run(...args),reply=JSON.parse(run.stdout) as ProgramEmission;
      mutate(reply);
      return {...run,stdout:JSON.stringify(reply)};
    });
    return prepared;
  };
  const configOutput=(reply:ProgramEmission)=>{
    const output=reply.outputs.find(output=>output.sourceFileName===f.path(target));
    assert.ok(output,'the reply has the imported JSON output');return output;
  };
  return {...f,prepare,configOutput,overlayPath:f.path(overlayFile),originalSha256:hash(original)};
}

test('referenced placement configs cannot become changed JSON program inputs',async t=>{
  for(const self of [false,true])await t.test(self?'referenced-config':'sibling-json',async()=>{
    const target=self?config:'dependency/data.json',original='{"compilerOptions":{"outDir":"./not-built"}}';
    const projected='{"compilerOptions":{"outDir":"/owned/mirror"}}';
    const f=configModuleFixture(config,target,original);
    const place=(reply:ProgramEmission)=>{reply.placementOverlays.push({
      path:f.overlayPath,originalSha256:f.originalSha256,bytes:projected,changedKeys:['outDir'],
    });};
    try{
      if(self){
        await assert.rejects(f.prepare('/subject',place),/overlay config is a program input: .*dependency\/tsconfig.json/);
      }else{
        const prepared=await f.prepare('/control',place);
        assert.equal(JSON.parse(f.data.read(f.published(prepared,target)).toString()).compilerOptions.outDir,'./not-built');
        assert.deepEqual(f.finish(prepared),{ready:true});
        await assert.rejects(f.prepare('/subject',reply=>{place(reply);f.configOutput(reply).text=projected;}),
          /emitted JSON differs from captured original: .*dependency\/data.json/);
      }
      assert.ok(!f.data.entries('/subject').some(file=>file.endsWith('/manifest.json')));
    }finally{f.worker.close();}
  });
});

test('a shared owner reuses emission and re-emits after a recorded input changes',()=>{
  const file='/project/dependency/value.ts';
  const observation=(value:number)=>({kind:'file' as const,path:file,value:hash('export const value='+value+';')});
  const f=ownerEmissionObservations([observation(19)]);
  const first=f.run(),hit=f.run();assert.deepEqual(hit,first);
  f.change(observation(23));
  const changed=f.run();assert.notDeepEqual(changed.observations,hit.observations);
  assert.deepEqual(f.calls.map(call=>call.mode),['emit','hit','emit']);assert.equal(f.records.length,2);
  assert.deepEqual(f.calls[0]?.record.observations,f.calls[1]?.record.observations);
  assert.notDeepEqual(f.calls[1]?.record.observations,f.calls[2]?.record.observations);
});

test('an owner configuration change invalidates its cached output placement',()=>{
  const path='/project/tsconfig.json',obs=(rootDir:string)=>({kind:'file' as const,path,value:hash(JSON.stringify({compilerOptions:{rootDir}}))});
  const f=ownerEmissionObservations([obs('.')]);
  const first=f.run('/mirror/project');
  f.change(obs('src'));
  const second=f.run('/mirror/project/src'),third=f.run('/mirror/project/src');
  assert.equal(first.options.outDir,'/mirror/project');assert.equal(second.options.outDir,'/mirror/project/src');assert.deepEqual(third,second);
  assert.deepEqual(f.calls.map(call=>call.mode),['emit','emit','hit']);
  assert.notDeepEqual(f.calls[0]?.record.observations,f.calls[1]?.record.observations);
  assert.deepEqual(f.calls[1]?.record.observations,f.calls[2]?.record.observations);
  assert.throws(()=>f.run('/not-the-owner-output'),/owner cache request changed/);
});

test('gate and standalone seals share owner emissions until their own run ends',async t=>{
  for(const kind of ['gate','standalone'] as const)await t.test(kind,()=>{
    const directory='/owned/run/tmp/dependencies',cap={
      version:1,source:'/project',sourceRevision:'1'.repeat(40),directory,
      admission:kind==='gate'?{kind,temporary:{path:'/owned/run/tmp',parent:'/owned/run'}}:{kind},
      seal:{version:2} as NonNullable<Parameters<typeof ownerRunScope>[0]['seal']>,
    };
    const raw=JSON.stringify(cap),owned={NTS_ORACLE_DEPENDENCIES:raw};
    const env={...owned,NTS_GATE_ENV_CONTEXT:JSON.stringify({owned,report:{version:1,host:owned}})};
    const scope=()=>ownerRunScope(cap,env,()=>directory+'/ready.json');
    assert.deepEqual(scope(),{directory,ledger:directory});
    const f=ownerEmissionObservations([{kind:'file',path:'/project/src/main.ts',value:hash(sample)}]);
    const first=f.run(undefined,join(scope()!.directory,'oracle-owners'));
    const second=f.run(undefined,join(scope()!.directory,'oracle-owners'));
    assert.deepEqual(second,first);
    assert.deepEqual(f.calls.map(call=>call.mode),['emit','hit']);
    const rawCalls=f.calls.map(call=>JSON.stringify({version:1,project:call.project,directory:call.directory,nodeVersion:'26.13.0',step:null,
      mode:call.mode,inputsSha256:hash(JSON.stringify(call.record.observations))})).join('\n')+'\n';
    const report=ownerEmissionCalls(cap,{drained:true},file=>{
      assert.equal(file,join(directory,'oracle-owner-calls.jsonl'));return rawCalls;
    });
    assert.equal(report.status,'complete');assert.equal(report.emits,1);assert.equal(report.hits,1);assert.equal(report.held,0);
    assert.deepEqual(report.owners.map(owner=>owner.project),[f.project]);
  });
});
test('a new actual emit diagnostic prevents publication after checking succeeds',()=>{
  const f=programAcceptanceObservations();
  assert.equal(f.accept().diagnostics,'');
  const record=structuredClone(f.compile);
  assert.ok(Object.values(f.proof.beforeDiagnostics).every(channel=>Array.isArray(channel)&&channel.length===0));
  record.proof={...f.proof,emitDiagnostics:[{code:2322,category:1,fileName:f.entry,pos:0,end:1,text:'known emit-only error'}]};
  assert.throws(()=>f.accept(record),/actual emit diagnostics were not accepted/);
});

function packageRouteFixture(repeated=false,both=false){
  const other='dependency/other.ts',otherJS='dependency/other.js';
  const imports=[
    {text:'mapped/value.ts',target:value},
    ...(repeated?[{text:'mapped/value.ts',target:value}]:[{text:'../dependency/value.ts',target:value}]),
    ...(both?[{text:'../dependency/other.ts',target:other}]:[]),
  ];
  const code=imports.map(item=>'import '+JSON.stringify(item.text)+';').join('\n');
  const f=programWorkerFixture({[main]:code,[value]:'export const value=19;',[other]:'export const other=23;export const value=37;'},{
    'tsconfig.json':{...simpleProgram(code),inputs:[main,value,...(both?[other]:[])],imports:{[main]:imports}},
    [config]:{roots:[value,...(both?[other]:[])],outputs:[
      {file:valueJS,source:value,text:'export const value=19;'},
      ...(both?[{file:otherJS,source:other,text:'export const other=23;export const value=37;'}]:[]),
    ]},
  });
  return {...f,other,runDeferred:deferredOwnerReply(f)};
}

function routeRecords(f:ReturnType<typeof packageRouteFixture>,prepared:OraclePrepared){
  const manifest=f.json(prepared.manifest) as OracleManifest;
  const record=f.json(join(dirname(prepared.manifest),'program/program-result.json')) as ProgramEmission;
  const routes=manifest.imports.map(route=>{
    const relation=record.checkerImports.find(value=>checkerImportIdentity(value)===route.relationSha256);
    assert.ok(relation);return {...route,relation};
  });
  const verify=(observed=routes)=>verifiedOwnerImportRoutes(f.path(main),observed,
    route=>manifest.sources[route.target]===route.execution&&route.project===f.path(config),
    ()=>manifest.inputs[f.path(main)],error=>{throw error;});
  return {manifest,record,routes,verify};
}

test('a package route cannot substitute another existing owner output',async t=>{
  const f=packageRouteFixture(false,true);
  try{
    const [prepared]=await f.worker.prepareBatch([f.request()],f.runDeferred);
    const control=routeRecords(f,prepared);
    assert.equal(control.verify().get('mapped/value.ts')?.target,f.path(value));
    const other=f.path(f.other);assert.ok(control.manifest.sources[other],'the substituted target is already owned');
    await t.test('producer relation',async()=>{
      await assert.rejects(f.worker.prepareBatch([f.request(main,'/changed')],async(...args)=>{
        const run=await f.runDeferred(...args),record=JSON.parse(run.stdout) as ProgramEmission;
        if(record.deferredImports.length)record.deferredImports[0]!.target=other;
        return {...run,stdout:JSON.stringify(record)};
      }),/checker import relation/);
      assert.equal(f.data.entries('/changed').some(path=>path.endsWith('/manifest.json')),false);
    });
    await t.test('loader relation',()=>{
      const routes=structuredClone(control.routes);
      routes[0]!.target=other;routes[0]!.execution=control.manifest.sources[other]!;
      assert.throws(()=>control.verify(routes),/checker import relation/);
    });
  }finally{f.worker.close();}
});

test('repeated static and dynamic package literals share one runtime route',async t=>{
  for(const repeated of [false,true])await t.test(repeated?'same-literal':'relative-control',async()=>{
    const f=packageRouteFixture(repeated);
    try{
      const [prepared]=await f.worker.prepareBatch([f.request()],f.runDeferred),control=routeRecords(f,prepared);
      const relations=control.record.checkerImports.filter(item=>item.file===f.path(main)&&item.specifier==='mapped/value.ts');
      assert.equal(relations.length,repeated?2:1);
      assert.equal(new Set(relations.map(item=>item.pos)).size,relations.length);
      assert.equal(control.verify().size,1);
      assert.equal(control.verify().get('mapped/value.ts')?.target,f.path(value));
    }finally{f.worker.close();}
  });
});

test('deferred imports in an unrelated checking root do not publish that root',async()=>{
  const unrelated='src/unrelated.ts',code="import {value} from 'mapped/value.ts';console.log('UNRELATED',value);";
  const f=programWorkerFixture({[main]:sample,[unrelated]:code,[value]:'export const value=23;'},{
    'tsconfig.json':{roots:[main,unrelated],inputs:[main,unrelated,value],imports:{[unrelated]:[{text:'mapped/value.ts',target:value}]},
      outputs:[...simpleProgram().outputs,{file:'src/unrelated.js',source:unrelated,text:code}]},
    [config]:{roots:[value],outputs:[{file:valueJS,source:value,text:'export const value=23;'}]},
  });
  try{
    const [prepared]=await f.worker.prepareBatch([f.request()],deferredOwnerReply(f)),manifest=f.json(prepared.manifest) as OracleManifest;
    assert.equal(f.data.read(f.published(prepared,main)).toString(),sample);
    assert.equal(Object.hasOwn(manifest.sources,f.path(unrelated)),false);
    assert.equal(Object.hasOwn(manifest.sources,f.path(value)),false);
    assert.deepEqual(manifest.imports,[]);
    const result=f.json(join(dirname(prepared.manifest),'program/program-result.json'));
    assert.ok(result.proof.beforeFiles.includes(f.path(unrelated)));
    assert.ok(result.deferredImports.some((item:{file:string})=>item.file===f.path(unrelated)));
    assert.deepEqual(f.finish(prepared),{ready:true});
  }finally{f.worker.close();}
});

test('configured build output is omitted from the captured runtime namespace',async()=>{
  for(const build of [false,true]){
    const outDir='/project/node_modules/.tsbuild/dist',file=join(outDir,'unread-build-state.js');
    const options={outDir:outDir as NonNullable<ProgramEmission['options']['outDir']>};
    const f=programWorkerFixture({[main]:sample}, {'tsconfig.json':{...simpleProgram(),options}});
    if(build)f.data.write(file,'throw Error("BUILD STATE MUST NOT BE CAPTURED");');
    try{
      const prepared=await f.worker.prepare(f.request()),manifest=f.json(prepared.manifest) as OracleManifest;
      assert.equal(f.data.read(f.published(prepared,main)).toString(),sample);
      assert.ok(!Object.keys(manifest.outputs).some(path=>path.endsWith('/unread-build-state.js')));
      assert.ok(!manifest.observations.some(fact=>fact.kind==='file'&&fact.path===file));
      assert.deepEqual(f.finish(prepared),{ready:true});
    }finally{f.worker.close();}
  }
});

test('runtime binding injection follows producer source identity for emitted modules',()=>{
  const runtimeRoot='/project/runtime',output='/session/program/javascript/main.js';
  for(const runtime of [false,true]){
    const source=runtime?join(runtimeRoot,'node/async_hooks/src/main.ts'):'/project/src/unrelated.ts';
    const observed=new Map([[output,{source}]]);
    const original=oracleModuleProducerSource(pathToFileURL(output).href,file=>observed.get(file));
    assert.equal(original,source);
    const bindings=outcomeBindingPath(original,runtimeRoot);
    assert.equal(bindings,runtime?join(runtimeRoot,'node/async_hooks/bindings.node.mjs'):null);
    assert.equal(outcomeBindingPath(output,runtimeRoot),null,'the emitted pathname itself cannot select a runtime binding');
  }
});

test('captured asset lookup distinguishes present absent and unobserved candidates',async t=>{
  for(const kind of ['present','absent','unobserved'] as const)await t.test(kind,()=>{
    const f=hookObservations(),source=kind==='present'?'/app/fixture.txt':kind==='absent'?'/app/missing.txt':'/unobserved/missing.txt';
    const target=join(f.root,source);
    if(kind==='present'){f.file(target,'19');f.assets.set(source,target);}
    if(kind==='absent')f.put(target,{kind:null,absent:true});
    const resolve=()=>oracleCapturedRuntimeFile(source,[f.root],(_root,path)=>f.domains().queryFile(path),
      path=>f.assets.get(path),(_root,queries)=>{
        const facts=oracleRuntimeQueryFacts({runtimeRoots:[f.root],identity:f.identity,
          runtimeKinds:{get:path=>f.nodes.get(path)?.kind},runtimeLinks:{get:path=>f.nodes.get(path)?.link},
          runtimeHashes:{get:path=>f.nodes.get(path)?.sha256}},queries,true);
        validateRuntimeObservations(facts,f.io.replayRuntime,()=>0);
      });
    if(kind==='unobserved')assert.throws(resolve,/oracle captured asset query was not observed/);
    else if(kind==='present'){assert.equal(resolve(),target);assert.equal(f.io.read(target).toString(),'19');}
    else assert.equal(resolve(),null);
  });
});

test('public program output ownership is mandatory before any executable is published',()=>{
  const f=programAcceptanceObservations(),record=f.accept(),proof=f.proof;
  assert.deepEqual(proof.beforeFiles,proof.afterFiles);assert.deepEqual(proof.beforeEdges,proof.afterEdges);
  assert.deepEqual(proof.beforeDiagnostics,proof.afterDiagnostics);
  const changed=Object.keys({...proof.beforeOptions,...proof.afterOptions})
    .filter(key=>JSON.stringify(Reflect.get(proof.beforeOptions,key))!==JSON.stringify(Reflect.get(proof.afterOptions,key))).sort();
  assert.deepEqual(changed,[...proof.changedOptions].sort());assert.ok(changed.includes('noEmit'));
  for(const key of ['module','moduleResolution','jsx','experimentalDecorators'])
    assert.deepEqual(Reflect.get(proof.beforeOptions,key),Reflect.get(proof.afterOptions,key),key+' belongs to the project');
  assert.equal(record.options.target,13);assert.equal(record.options.useDefineForClassFields,true);
  assert.ok(changed.every(key=>ORACLE_EMIT_OPTIONS.some(item=>item.name===key)));
  assert.ok(record.outputs.some(file=>file.sourceFileName===f.entry));
  for(const owner of [undefined,join(f.root,'foreign.ts')]){
    const mutated=structuredClone(f.compile),file=mutated.outputs[0]!;
    if(owner)file.sourceFileName=owner;else delete file.sourceFileName;
    assert.throws(()=>f.accept(mutated),/executable has no captured source owner/);
  }
});

test('the complete declared input join includes nonemitted declaration files',()=>{
  const f=programAcceptanceObservations(
    "import type {Marker} from './types.js';const value:Marker={value:19};console.log(value.value);\n",
    'export interface Marker{value:number}\n',
  );
  const record=f.accept();
  assert.ok(record.inventory.some(file=>file.path===f.types&&file.declaration));
  assert.ok(record.observations.some(row=>row.kind==='file'&&row.path===f.types&&typeof row.value==='string'));
  assert.ok(!record.outputs.some(output=>output.sourceFileName===f.types));
  record.observations=record.observations.filter(row=>row.kind!=='file'||row.path!==f.types);
  assert.throws(()=>f.accept(record),/program input has no captured file answer/);
});

test('checking intent never becomes the bytes of an imported config JSON module',async()=>{
  const project='tsconfig.json',original='{"compilerOptions":{"noEmit":false}}';
  const projected='{"compilerOptions":{"noEmit":true}}';
  for(const self of [false,true]){
    const target=self?project:'data.json',f=configModuleFixture(project,target,original);
    const overlay=(reply:ProgramEmission)=>{reply.overlay={
      path:f.overlayPath,originalSha256:f.originalSha256,bytes:projected,changedKey:'compilerOptions.noEmit',
    };};
    try{
      if(self){
        await assert.rejects(f.prepare('/subject',overlay),/checking overlay config is a program input: .*tsconfig.json/);
      }else{
        const prepared=await f.prepare('/control',overlay),data=f.data.read(f.published(prepared,target)).toString();
        assert.equal(data,original);
        assert.equal(JSON.parse(data).compilerOptions.noEmit,false);
        assert.deepEqual(f.finish(prepared),{ready:true});
        await assert.rejects(f.prepare('/subject',reply=>{overlay(reply);f.configOutput(reply).text=projected;}),
          /emitted JSON differs from captured original: .*data.json/);
      }
      assert.ok(!f.data.entries('/subject').some(file=>file.endsWith('/manifest.json')));
    }finally{f.worker.close();}
  }
});

test('both program byte joins preserve BOM, Unicode and nonemitted type inputs',()=>{
  const source='\uFEFFimport type {Marker} from "./types.js";\r\nconst value:Marker={value:"é"};console.log(value.value);\r\n';
  const f=programAcceptanceObservations(source,'export interface Marker{value:string}\n');
  const control=f.accept();
  const bytes=createHash('sha256').update(Buffer.from(source)).digest('hex');
  assert.equal(control.inputHashes.checking[f.entry],bytes);assert.equal(control.inputHashes.emission[f.entry],bytes);
  for(const program of ['checking','emission'] as const){
    const record=structuredClone(f.compile);
    assert.ok(record.inputHashes[program][f.types]);
    record.inputHashes[program][f.types]='0'.repeat(64);
    assert.throws(()=>f.accept(record),/program input bytes differ from captured original/);
  }
});

