import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {dirname,join,relative} from 'node:path';
import {test} from 'node:test';
import {
  CaseBudgetError,captureDependencies,dependencyCapability,dependencyCleanupFailure,dependencyPackageInventory,
  protectDependencyImage,sealDependencyCapability,ToolingInstrumentError,
  type DependencyCapability,type DependencyCaptureIO,type DependencyImage,type DependencyRepository,
} from './oracle-dependencies.ts';
import {assertSealedOracleRun,dependencySealIdentity,dependencySealReady} from './oracle-seal/main.ts';
import {oracleLegacyMainQueries} from './oracle-runtime.ts';
import {assertOracleProducerSource} from './oracle-workspace-fixture.ts';
import {observed,requiredObservation} from './oracle-test-observations.ts';
import {compileRuntimeRepositoryClaims} from '../gate/rust-input-claims.ts';
import type {HostObservations} from '../gate/host-observations.ts';
import {identity} from '../inputs/dependency-inputs.ts';
import type {DependencyEntry} from '../inputs/dependency-inventory.ts';

const digest=(bytes:string|Buffer)=>createHash('sha256').update(bytes).digest('hex');
const ROOT='/repo';
const RUN='/run';
const PACKAGE='packages/one/package.json';
const COMMAND='packages/one/command.js';
const VALUE='packages/one/value.ts';
const UNREAD='packages/one/unread.ts';
const PRODUCER='tooling/inputs/dependency-inventory.ts';
const NODE={version:'26.13.0',platform:'linux',arch:'x64'};
const PIN={spec:'pnpm@10.0.0',declared:'pnpm@10.0.0',version:'10.0.0',sha512:'pin'};
const LOCK='lockfile bytes';
const FILES={
  'package.json':'{"private":true,"packageManager":"pnpm@10.0.0"}',
  'pnpm-lock.yaml':LOCK,
  'pnpm-workspace.yaml':'packages: [packages/*]',
  [PACKAGE]:'{"name":"owned-one","version":"1.0.0","bin":{"owned":"./command.js"}}',
  [COMMAND]:'#!/usr/bin/env node\nconsole.log(1);\n',
  [VALUE]:'export const value=19;',
  [UNREAD]:'export const unread=73;',
  [PRODUCER]:'inventory recipe',
  'docs/outside.md':'outside input control',
};
type Source={head:string;work:Map<string,string>;revisions:Map<string,ReadonlyMap<string,string>>};
type StoredFile={bytes:Buffer;ino:bigint;mode:bigint;mtime:bigint;ctime:bigint};
function canonical(cap:DependencyCapability):NodeJS.ProcessEnv{
  const raw=JSON.stringify(cap);
  const owned={NTS_ORACLE_DEPENDENCIES:raw};
  return {NTS_ORACLE_DEPENDENCIES:raw,NTS_GATE_ENV_CONTEXT:JSON.stringify({owned,report:{version:1,host:owned},resolutionOwner:{pid:73}})};
}

function fixture(){
  const sources=new Map<string,Source>(),stored=new Map<string,StoredFile>(),directories=new Set<string>();
  const images=new Map<string,DependencyEntry[]>();
  const waits=new Set<string>(),leases=new Set<string>(),locks=new Set<string>();
  const report:string[]=[],builds:string[]=[];
  const node={...NODE};
  let serial=0n,tick=0,exit=0,wait=false;
  const now=()=>++tick;
  const host=observed<HostObservations>('host',{now});
  const source=(path:string)=>requiredObservation('repository',sources,path);
  const commit=(root=ROOT)=>{
    const tree=source(root);
    tree.head=String(++serial).padStart(40,'0');tree.revisions.set(tree.head,new Map(tree.work));
  };
  const addSource=(root:string,files:Iterable<readonly [string,string]>)=>{
    sources.set(root,{head:'',revisions:new Map(),work:new Map(files)});commit(root);
  };
  addSource(ROOT,Object.entries(FILES));
  const revision=(root:string,name:string)=>requiredObservation('revision',source(root).revisions,name==='HEAD'?source(root).head:name);
  const repository=observed<DependencyRepository>('repository adapter',{
    canonical:path=>{source(path);return path;},
    head:path=>source(path).head,
    read:(root,path)=>Buffer.from(requiredObservation('working bytes',source(root).work,path)),
    exists:(root,path)=>source(root).work.has(path),
    recipe:()=>[PRODUCER],
    tracked:root=>[...revision(root,'HEAD').keys()].sort(),
    dirty:(root,paths)=>paths.some(path=>source(root).work.get(path)!==revision(root,'HEAD').get(path)),
    tree:(root,rev,paths)=>[...revision(root,rev)]
      .filter(([path])=>!paths||paths.some(spec=>path===spec||path.startsWith(spec+'/')))
      .sort(([a],[b])=>Buffer.compare(Buffer.from(a),Buffer.from(b)))
      .map(([path,bytes])=>`100644 blob ${digest(bytes).slice(0,40)}\t${path}`),
    show:(root,rev,path)=>requiredObservation('committed bytes',revision(root,rev),path),
    manager:()=>PIN,
    async select(cap,paths,onCommand){
      const root=cap.source,files=revision(root,cap.sourceRevision);
      assert.ok(paths.includes(PACKAGE),'workspace metadata reached the package manager');
      const commands=new Map([
        [JSON.stringify(['--version']),PIN.version],
        [JSON.stringify(['--recursive','--include-workspace-root','list','--depth=-1','--json']),JSON.stringify([{path:root},{path:join(root,'packages/one')}])],
      ]);
      return identity(root,{pin:PIN,run:async args=>{
        onCommand();return requiredObservation('package-manager command',commands,JSON.stringify(args));
      }},{
        read:file=>Buffer.from(requiredObservation('installer bytes',files,relative(root,file))),
        regularFile:file=>files.has(relative(root,file))||undefined,
        realpath:file=>{
          if(file!==root&&file!==join(root,'packages/one'))throw Error('missing importer realpath observation: '+file);
          return file;
        },
        runtime:{node:node.version,platform:node.platform,arch:node.arch},
      });
    },
  });
  const file=(path:string)=>requiredObservation('image bytes',stored,path);
  const read=(path:string)=>file(path).bytes;
  const write=(path:string,text:Buffer|string)=>{
    const old=stored.get(path),at=++serial;
    stored.set(path,{bytes:Buffer.from(text),ino:old?.ino??at,mode:old?.mode??0o644n,mtime:at,ctime:at});
  };
  const chmod=(path:string,mode:number)=>{const entry=file(path);entry.mode=BigInt(mode);entry.ctime=++serial;};
  const inspect=(path:string)=>{
    const entry=file(path);
    return {file:true,dev:1n,ino:entry.ino,uid:1000n,mode:0o100000n|entry.mode,nlink:1n,size:BigInt(entry.bytes.length),mtimeNs:entry.mtime,ctimeNs:entry.ctime};
  };
  const helper=()=>digest('fixture provisioner');
  const io=observed<DependencyCaptureIO>('dependency capture',{
    repository,helper,node,
    host:()=>host,
    seal:{inspect,now,append:(path,text)=>write(path,(stored.get(path)?.bytes.toString()??'')+text)},
    wallNow:()=>1000+tick,
    read,exists:path=>stored.has(path)||directories.has(path),
    mkdir:path=>{directories.add(path);},
    publish(path,value){assert.ok(!stored.has(path),'new publication: '+path);write(path,JSON.stringify(value,null,2)+'\n');},
    write,chmod,inventory:path=>requiredObservation('image inventory',images,path),
    packageMetadata(path){throw Error('missing package metadata observation: '+path);},
    admission(cap){
      return async ({signal})=>{
        if(wait){
          waits.add(cap.directory);
          try{await new Promise<never>((_resolve,reject)=>{
            signal?.throwIfAborted();
            if(!signal)throw Error('missing cancellation signal');
            signal.addEventListener('abort',()=>reject(signal.reason),{once:true});
          });}finally{waits.delete(cap.directory);}
        }
        leases.add(cap.directory);
        return {
          snapshot:{context:cap.admission.kind,freeBytes:64*2**30,diskFloorBytes:40*2**30,mount:'/run',reservedBytes:2**30,admitted:true},
          lease:{id:'receipt',pid:73,identity:'process-73',path:cap.directory,bytes:2**30,release:()=>{assert.ok(leases.delete(cap.directory));}},
        };
      };
    },
    lock(path){
      if(locks.has(path))return null;
      locks.add(path);return {close:()=>{assert.ok(locks.delete(path));}};
    },
    async build(cap,inputSha256,_env,_signal,accept){
      assert.equal(digest(read(join(cap.directory,'install-inputs.json'))),inputSha256);
      builds.push(cap.source);
      const tree=join(cap.directory,'tree');
      const entries:DependencyEntry[]=[{path:'node_modules',kind:'directory',mode:0o555}];
      const files=revision(cap.source,cap.sourceRevision);
      for(const path of [COMMAND]){
        const bytes=requiredObservation('installed command bytes',files,path);
        write(join(tree,path),bytes);entries.push({path,kind:'file',mode:0o555,bytes:Buffer.byteLength(bytes),sha256:digest(bytes)});
      }
      if(exit===0){
        directories.add(join(tree,'node_modules'));images.set(tree,entries);
        write(join(cap.directory,'build-result.json'),JSON.stringify({entries,allocatedBytes:4096}));
      }
      const result={run:{status:exit,signal:null,out:exit===0?'':'frozen install refused',stdout:'',stderr:'',elapsedMs:1},
        args:['run-own-producer'],scope:'/fixture',peakBytes:4096,cpu:{usage_usec:13,user_usec:10,system_usec:3},oom:0};
      accept(result);return result;
    },
    report:text=>{report.push(text);},
  });
  const cap=(name:string,root=ROOT,temporary?:DependencyCapability['temporary'])=>
    dependencyCapability(root,join(RUN,name,'tmp','dependencies'),{kind:'standalone'},null,{},temporary,repository,helper);
  const cold=(cap:DependencyCapability,signal?:AbortSignal,env=canonical(cap))=>captureDependencies(cap,signal,env,io);
  const seal=(cap:DependencyCapability)=>sealDependencyCapability(cap,canonical(cap),undefined,io);
  const calls=(cap:DependencyCapability)=>(stored.get(join(cap.directory,'oracle-dependency-calls.jsonl'))?.bytes.toString().trim()??'')
    .split('\n').filter(Boolean).map(line=>JSON.parse(line));
  return {io,cap,cold,seal,calls,builds,report,required:read,write,chmod,file,inspect,stored,images,directories,
    waits,leases,locks,source,addSource,commit,fail:()=>{exit=1;},block:()=>{wait=true;},
    change:(path:string,text:string,root=ROOT)=>source(root).work.set(path,text),
    delete:(path:string)=>source(ROOT).work.delete(path),
    json:(path:string)=>JSON.parse(read(path).toString('utf8')),
    acquire:(cap:DependencyCapability)=>dependencySealReady(cap,canonical(cap),io.node.version,io.seal),
    assertSealed:(cap:DependencyCapability,env=canonical(cap))=>assertSealedOracleRun(env,'linux',io.node.version,io.seal),
  };
}

test('producer fixture direct entry refuses a real source before any gate write',()=>{
  assert.doesNotThrow(()=>assertOracleProducerSource('/own/tree','/own'));
  assert.throws(()=>assertOracleProducerSource('/real-source','/own'),/producer fixture source must be its acquired staged tree/);
});

test('owned producer fixture retains cold/hit accounting and prepares before a zero-memory consumer',async()=>{
  const f=fixture(),cap=f.cap('accounting'),counts:number[]=[];
  const first=await f.cold(cap);counts.push(f.calls(cap).length);
  assert.equal(await f.cold(cap),first);counts.push(f.calls(cap).length);
  await assert.rejects(f.cold({...cap,helperSha256:'0'.repeat(64)}),/provisioner source mismatch/);counts.push(f.calls(cap).length);
  assert.deepEqual(counts,[1,2,2]);
  assert.deepEqual(f.calls(cap).map(row=>row.mode),['cold','hit']);
  assert.ok(f.calls(cap)[0].wallMs>0);
  assert.ok(f.json(first).cost.peakBytes>0);
  assert.deepEqual(f.builds,[ROOT]);
  const sealed=await f.seal(cap);
  const inaccessible=observed<DependencyCaptureIO>('zero-memory consumer',{node:f.io.node,seal:f.io.seal});
  assert.equal(await captureDependencies(sealed,undefined,canonical(sealed),inaccessible),first);
});

test('dependency cleanup preserves the original budget or instrument classification and both causes',()=>{
  const cleanup=Error('release refused'),budget=new CaseBudgetError('actual preparation budget'),instrument=new ToolingInstrumentError('tooling-setup','actual missing observation');
  for(const primary of [budget,instrument]){
    const combined=dependencyCleanupFailure({error:primary},cleanup);
    assert.equal(combined.constructor,primary.constructor);
    if(combined instanceof ToolingInstrumentError)assert.equal(combined.kind,instrument.kind);
    assert.ok(combined.cause instanceof AggregateError);assert.deepEqual(combined.cause.errors,[primary,cleanup]);
    assert.match(combined.message,/actual/);assert.match(combined.message,/release refused/);
  }
  const afterReady=dependencyCleanupFailure(undefined,cleanup);assert.ok(afterReady instanceof ToolingInstrumentError);assert.equal(afterReady.kind,'tooling-cleanup');
});

test('dependency protection rejects external inodes before any chmod and private copies leave the origin unchanged',()=>{
  const root='/image',origin={ino:1,mode:0o644,bytes:'origin bytes',links:2};
  const before={...origin},privateFile={ino:2,mode:0o644,bytes:'private bytes',links:1};
  const files=new Map([[root+'/a-private',privateFile],[root+'/z-shared',origin]]);
  const inventory=():DependencyEntry[]=>[...files].map(([path,value])=>({path:relative(root,path),kind:'file',mode:value.mode,bytes:value.bytes.length,sha256:digest(value.bytes)}));
  const modes=new Map<string,number>();
  const io={inventory,links:(path:string)=>requiredObservation('links',files,path).links,chmod:(path:string,mode:number)=>{
    modes.set(path,mode);
    if(path!==root)requiredObservation('protection file',files,path).mode=mode;
  }};
  assert.throws(()=>protectDependencyImage(root,io),/shares a regular-file inode: z-shared/);
  assert.equal(modes.size,0);assert.deepEqual(origin,before);
  const copy={...origin,ino:3,links:1};files.set(root+'/z-shared',copy);
  assert.notEqual(copy.ino,origin.ino);assert.equal(copy.links,1);
  assert.deepEqual(protectDependencyImage(root,io),inventory());
  assert.equal(copy.mode,0o444);assert.deepEqual(origin,before);
});

test('complete package inventories are stable across scratch roots and cover a Node-probed missing index',()=>{
  const file=(path:string,bytes:string):DependencyEntry=>({path,kind:'file',mode:0o444,bytes:bytes.length,sha256:digest(bytes)});
  const inventory=(root:string)=>[
    file('node_modules/.bin/shim','#!/bin/sh\nNODE_PATH='+root),
    file('node_modules/.modules.yaml','prunedAt: '+root),
    file('node_modules/.pnpm-workspace-state-v1.json',JSON.stringify({lastValidatedTimestamp:root})),
    file('node_modules/pkg/package.json','{"name":"pkg","version":"1.0.0"}'),
  ];
  const key=(rows:DependencyEntry[])=>digest(JSON.stringify(dependencyPackageInventory(rows)));
  const first=inventory('/first'),second=inventory('/second'),before=key(first);
  assert.equal(before,key(second));
  const probed='node_modules/pkg/index.js';
  assert.ok(oracleLegacyMainQueries('/node_modules/pkg',null).includes('/'+probed));
  assert.ok(!first.some(row=>row.path===probed));
  first.push(file(probed,'module.exports=19;'));
  assert.notEqual(key(first),before);assert.notEqual(key(first),key(second));
});

test('an ordinary sealed producer image is registered to its run and a failed close retains its exact identity',async()=>{
  const f=fixture(),owned={path:'/run/owned/tmp',parent:'/run/owned',dev:1,ino:2,uid:1000};
  const temp={owned,home:RUN},cap=f.cap('owned',ROOT,temp);
  const missing=structuredClone(cap);Reflect.deleteProperty(missing.temporary!,'home');
  await assert.rejects(f.seal(missing),/temporary requires its bound validation home/);
  const sealed=await f.seal(cap);
  assert.deepEqual(sealed.temporary,temp);assert.ok(sealed.seal);
  const ready=sealed.seal.record,tree=join(dirname(ready),'tree');
  assert.ok(f.io.exists(join(tree,'node_modules')));
  assert.equal(await f.cold(sealed),ready);
  assert.deepEqual(f.builds,[ROOT]);assert.deepEqual(f.inspect(ready).ino,BigInt(sealed.seal.identity.ino));
});

test('committing an unrelated file preserves an existing dependency image',async()=>{
  const f=fixture(),cap=f.cap('one'),ready=await f.cold(cap),semantic=join(dirname(ready),'semantic.json'),before=f.required(semantic);
  f.change('docs/outside.md','committed outside-only change');f.commit();
  assert.equal(await f.cold(cap),ready);assert.deepEqual(f.required(semantic),before);
});

test('workspace execution stays live while the image binds metadata and declared bin targets',async()=>{
  const f=fixture(),initial=f.cap('workspace-live'),ready=await f.cold(initial),imageBytes=f.required(ready),image:DependencyImage=f.json(ready);
  assert.ok(!image.inputSet.paths.includes('packages/one'));
  assert.ok(image.inputSet.paths.includes(COMMAND));
  assert.equal(f.io.exists(join(dirname(ready),'tree',VALUE)),false);
  const semantic=f.json(join(dirname(ready),'semantic.json'));
  assert.ok(!semantic.packages.some((row:{path:string})=>row.path.startsWith('packages/one/')));
  const sealed=await f.seal(initial);assert.equal(f.acquire(sealed),ready);
  for(const value of [19,23]){
    if(value===23){f.change(VALUE,'export const value=23;');f.commit();}
    assert.equal(await f.cold(initial),ready);assert.deepEqual(f.required(ready),imageBytes);
    const files=['src/main.ts',VALUE];
    const claims=compileRuntimeRepositoryClaims(ROOT,{files,ownedFiles:files,moduleFiles:[],hostFiles:[],placingFiles:[],stagingFiles:[],directories:[],optionalFiles:[],memberships:[],projectMatches:[],observations:[]});
    assert.equal(claims.match({kind:'content',following:'follow'},{state:'resolved',path:join(ROOT,VALUE)}).kind,'claimed');
    assert.notEqual(claims.match({kind:'content',following:'follow'},{state:'resolved',path:join(ROOT,UNREAD)}).kind,'claimed');
    assert.equal(f.io.repository.read(ROOT,VALUE).toString(),'export const value='+value+';');
  }
  f.change(UNREAD,'export const unread=97;');f.commit();
  assert.equal(await f.cold(initial),ready);assert.deepEqual(f.required(ready),imageBytes);
  f.change(COMMAND,'#!/usr/bin/env node\nconsole.log(2);\n');f.commit();
  assert.equal(f.cap('bin-input-only').producerSha256,initial.producerSha256);
  await assert.rejects(f.cold(initial),/install inputs changed/);
  const next=await f.cold(f.cap('workspace-bin-changed')),after:DependencyImage=f.json(next);
  assert.notEqual(after.inputSet.identity.key,image.inputSet.identity.key);
  assert.notDeepEqual(f.required(join(dirname(next),'tree',COMMAND)),f.required(join(dirname(ready),'tree',COMMAND)));
});

test('the shared inventory leaf is sealed by the dependency producer identity and invalidates an old image',async()=>{
  const f=fixture(),original=f.cap('inventory-before'),ready=await f.cold(original);
  const before=f.json(join(dirname(ready),'semantic.json'));
  f.change(PRODUCER,FILES[PRODUCER]+'\n// private inventory identity control');f.commit();
  const changed=f.cap('inventory-after');assert.notEqual(changed.producerSha256,original.producerSha256);
  await assert.rejects(f.cold(original),/dependency producer source changed/);
  const after=f.json(join(dirname(await f.cold(changed)),'semantic.json'));
  assert.equal(before.producerSha256,original.producerSha256);assert.equal(after.producerSha256,changed.producerSha256);
  assert.notEqual(after.producerSha256,before.producerSha256);
});

test('committing a workspace manifest invalidates its install input identity',async()=>{
  const f=fixture(),cap=f.cap('one'),ready=await f.cold(cap),before=f.required(join(dirname(ready),'semantic.json'));
  f.change(PACKAGE,FILES[PACKAGE].replace('1.0.0','1.0.1'));f.commit();
  await assert.rejects(f.cold(cap),/committed install inputs changed/);
  const next=await f.cold(f.cap('two'));assert.notDeepEqual(f.required(join(dirname(next),'semantic.json')),before);
});

test('an unrelated dirty file does not block dependency capture reuse',async()=>{
  const f=fixture(),cap=f.cap('one'),ready=await f.cold(cap),semantic=join(dirname(ready),'semantic.json'),before=f.required(semantic);
  f.change('docs/outside.md','dirty outside-only change');
  assert.equal(await f.cold(cap),ready);assert.deepEqual(f.required(semantic),before);
});

test('a completed cold capture publishes its admission receipt and leaves no disk wait',async()=>{
  const f=fixture(),cap=f.cap('disk-lifetime'),ready=await f.cold(cap);
  const receipt=f.json(join(dirname(ready),'admission.json'));
  assert.equal(receipt.admitted,true);assert.equal(receipt.claim.bytes,2**30);assert.equal(receipt.claim.pid,73);
  assert.equal(f.waits.size,0);assert.equal(f.leases.size,0);
  assert.equal(await f.cold(cap),ready);assert.equal(f.waits.size,0);
  assert.equal(f.builds.length,1);
});

test('a real failed producer drains and leaves no disk wait',async()=>{
  const f=fixture(),cap=f.cap('failed'),directory=join(cap.directory,'node-'+NODE.version);f.fail();
  await assert.rejects(f.cold(cap),/capture not measured.*frozen install refused/);
  const receipt=f.json(join(directory,'admission.json'));assert.equal(receipt.admitted,true);assert.ok(receipt.claim.id);
  const command=f.json(join(directory,'command.json'));assert.ok(Number.isInteger(command.status)&&command.status!==0);
  assert.match(f.required(join(directory,'failed.json')).toString(),/tooling-setup/);
  assert.equal(f.waits.size,0);assert.equal(f.leases.size,0);assert.equal(f.locks.size,0);
  assert.equal(f.io.exists(join(directory,'ready.json')),false);
});

test('canceling an admission wait ends its wait record',async()=>{
  const f=fixture(),cap=f.cap('canceled'),controller=new AbortController();f.block();
  const directory=join(cap.directory,'node-'+NODE.version);
  const pending=f.cold(cap,controller.signal),result=assert.rejects(pending,/cancel/);
  await new Promise<void>(resolve=>setImmediate(resolve));
  assert.ok(f.io.exists(join(directory,'started.json')));
  assert.deepEqual([...f.waits],[directory]);controller.abort();
  await result;assert.equal(f.waits.size,0);assert.equal(f.builds.length,0);assert.equal(f.locks.size,0);
});

test('a dirty workspace input blocks dependency capture',async()=>{
  const f=fixture(),cap=f.cap('one');await f.cold(cap);
  f.change(PACKAGE,FILES[PACKAGE].replace('1.0.0','1.0.1'));
  await assert.rejects(f.cold(cap),/install input is dirty/);
});

test('the consuming Node version owns a distinct dependency image directory',async()=>{
  const f=fixture(),cap=f.cap('version'),ready=await f.cold(cap);
  assert.equal(dirname(ready),join(cap.directory,'node-'+NODE.version));
  assert.equal(await f.cold(cap),ready);
  const calls=f.calls(cap);
  assert.deepEqual(calls.map(row=>row.mode),['cold','hit']);
  assert.ok(calls[0].pnpmSelectionCommands>0);assert.equal(calls[1].pnpmSelectionCommands,0);
  f.io.node.version='26.14.0';
  assert.equal(dirname(await f.cold(cap)),join(cap.directory,'node-26.14.0'));
});

test('deleting a committed workspace member after capability creation holds before building',async()=>{
  const f=fixture(),cap=f.cap('not-built');await f.cold(f.cap('complete-control'));
  f.delete(PACKAGE);f.commit();
  await assert.rejects(f.cold(cap),/committed install inputs changed/);
  assert.equal(f.builds.length,1);
});

test('adding committed workspace metadata outside the old member paths holds before building',async()=>{
  const f=fixture(),cap=f.cap('not-built');await f.cold(f.cap('complete-control'));
  f.change('packages/two/package.json','{"name":"owned-two","version":"1.0.0"}');f.commit();
  await assert.rejects(f.cold(cap),/committed install inputs changed/);
  assert.equal(f.builds.length,1);
});

test('ordinary preparation reuses its parent image only for identical source inputs',async()=>{
  const f=fixture(),parent=await f.seal(f.cap('parent'));
  assert.ok(parent.seal);const parentBytes=f.required(parent.seal.record);
  for(const mutation of ['same','manifest','bin','producer']){
    const source='/copy-'+mutation;f.addSource(source,f.source(ROOT).work);
    if(mutation==='manifest')f.change(PACKAGE,FILES[PACKAGE].replace('1.0.0','1.0.1'),source);
    if(mutation==='bin')f.change(COMMAND,FILES[COMMAND]+'// changed command',source);
    if(mutation==='producer')f.change(PRODUCER,FILES[PRODUCER]+'// changed recipe',source);
    if(mutation!=='same')f.commit(source);
    const candidate={...f.cap('candidate-'+mutation,source),parentImage:parent};
    const prepared=await f.seal(candidate);
    assert.ok(prepared.seal);assert.equal(prepared.source,source);assert.equal(prepared.parentImage,undefined);
    assert.equal(prepared.seal.record===parent.seal.record,mutation==='same',mutation);
    assert.deepEqual(f.required(parent.seal.record),parentBytes);
    assert.deepEqual(dependencySealIdentity(parent.seal.record,f.inspect),parent.seal.identity);
    if(mutation==='same'){
      assert.equal(f.io.exists(join(candidate.directory,'node-'+NODE.version)),false);
      const forged={...candidate,parentImage:{...parent,seal:{...parent.seal,semanticSha256:'0'.repeat(64)}}};
      await assert.rejects(f.seal(forged),/parent oracle image seal changed/);
      assert.equal(prepared.seal.version,2);assert.equal(prepared.seal.source,source);assert.equal(prepared.seal.sourceRevision,prepared.sourceRevision);
      assert.doesNotThrow(()=>f.assertSealed(prepared));
      const third={...prepared,source:'/third-tree'};
      assert.throws(()=>f.assertSealed(third),/oracle dependency seal changed/);
      await assert.rejects(f.seal(third),/oracle dependency seal changed/);
      const changedRevision={...prepared,sourceRevision:'f'.repeat(40)};
      assert.throws(()=>f.acquire(changedRevision),/oracle dependency seal changed/);
      const old=structuredClone(prepared);Reflect.set(old.seal!,'version',1);
      assert.throws(()=>f.assertSealed(old),/unsupported oracle dependency seal version 1; expected 2/);
      assert.equal(await f.cold(prepared),parent.seal.record);
    }
  }
});

test('a run dependency seal rejects a same-byte rewrite after the unchanged positive control',async()=>{
  const f=fixture(),cap=await f.seal(f.cap('sealed')),ready=await f.cold(cap),bytes=f.required(ready),mtime=f.file(ready).mtime;
  assert.equal(await f.cold(cap),ready);assert.deepEqual(f.required(ready),bytes);
  f.chmod(ready,0o644);f.write(ready,bytes);f.chmod(ready,0o444);f.file(ready).mtime=mtime;
  assert.deepEqual(f.required(ready),bytes);
  await assert.rejects(f.cold(cap),error=>error instanceof ToolingInstrumentError&&error.kind==='tooling-setup'&&/oracle dependency seal changed/.test(error.message));
});

test('outside a canonical run dependency acquisition retains full live input validation',async()=>{
  const f=fixture(),cap=f.cap('outside-run'),acquire=()=>f.cold(cap,undefined,{});
  const ready=await acquire();assert.equal(await acquire(),ready);
  f.change(PACKAGE,FILES[PACKAGE].replace('1.0.0','1.0.1'));
  await assert.rejects(acquire(),/install input is dirty/);
});

test('every run seal identity and declared handoff is checked before reuse',async t=>{
  const f=fixture();
  for(const mutation of ['replacement','mode','missing'] as const)await t.test(mutation,async()=>{
    const cap=await f.seal(f.cap(mutation)),ready=await f.cold(cap),bytes=f.required(ready);
    assert.equal(await f.cold(cap),ready);
    if(mutation==='replacement'){f.stored.delete(ready);f.write(ready,bytes);f.chmod(ready,0o444);}
    else if(mutation==='mode')f.chmod(ready,0o644);
    else f.stored.delete(ready);
    await assert.rejects(f.cold(cap),/oracle dependency seal changed/);
  });
  const cap=await f.seal(f.cap('schema'));
  assert.equal(await f.cold(cap),cap.seal!.record);
  for(const field of ['dev','ino','uid','mode','nlink','size','mtimeNs','ctimeNs'])for(const value of [null,1,'invalid','0']){
    const changed=structuredClone(cap);Reflect.set(changed.seal!.identity,field,value);
    if(JSON.stringify(changed)===JSON.stringify(cap))continue;
    await assert.rejects(f.cold(changed),/oracle dependency seal changed/,field+': '+value);
  }
  const invalid=canonical(cap),context=JSON.parse(invalid.NTS_GATE_ENV_CONTEXT!);
  context.report.host.NTS_ORACLE_DEPENDENCIES='different parent record';invalid.NTS_GATE_ENV_CONTEXT=JSON.stringify(context);
  await assert.rejects(f.cold(cap,undefined,invalid),/oracle dependency seal changed/);
  const wrongVersion=structuredClone(cap);wrongVersion.seal!.nodeVersion='25.0.0';
  await assert.rejects(f.cold(wrongVersion),/oracle dependency seal changed/);
});
