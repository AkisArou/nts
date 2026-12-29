import assert from 'node:assert/strict';
import {dirname,join,relative} from 'node:path';
import {writeFileSync} from 'node:fs';
import {test} from 'node:test';
import {
  CaseBudgetError,captureDependencies,dependencyCleanupFailure,dependencyPackageInventory,
  protectDependencyImage,ToolingInstrumentError,
  type DependencyCaptureIO,type DependencyImage,
} from './oracle-dependencies.ts';
import {dependencySealIdentity,dependencyCaptureIdentity,DEPENDENCY_CAPABILITY_FIELDS} from './oracle-seal/main.ts';
import {oracleLegacyMainQueries} from './oracle-runtime.ts';
import {assertOracleProducerSource} from './oracle-workspace-fixture.ts';
import {observed,requiredObservation} from './oracle-test-observations.ts';
import {compileRuntimeRepositoryClaims} from '../gate/rust-input-claims.ts';
import type {DependencyEntry} from '../inputs/dependency-inventory.ts';
import {generatedJavaScript} from '../gate/generated-javascript.ts';
import {fixtureEnvironment,testEnvironmentHandoff} from '../gate/test-environment.ts';
import {ownMemoryEnv} from '../gate/test-memory.ts';
import {testScratch} from '../gate/test-scratch.ts';
import {spawnTest} from '../gate/test-wait.ts';

import {dependencyObservations as fixture,digest,ROOT,RUN,PACKAGE,COMMAND,VALUE,UNREAD,PRODUCER,NODE,FILES,canonical} from './oracle-dependency-observations-fixture.ts';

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

test('a thrown dependency capture releases its nested claim before the caller exits',t=>{
  const root=testScratch(t,'failed-capture-growth'), script=join(root,'throw.mjs');
  const memory=new URL('../census/worker-memory.ts',import.meta.url).href;
  writeFileSync(script,generatedJavaScript(`
import assert from "node:assert/strict";
import {mock} from "node:test";
import {admitJob,recordJobPeak} from ${JSON.stringify(new URL('../gate/job-admission.ts',import.meta.url).href)};
import {hostObservations} from ${JSON.stringify(new URL('../gate/host-observations.ts',import.meta.url).href)};
import {readdirSync} from "node:fs";
import {join} from "node:path";
import {lineDir,readStarted,STARTED_DIR} from ${JSON.stringify(new URL('../gate/live-admission.ts',import.meta.url).href)};
const GiB=2**30,env=${testEnvironmentHandoff()};
assert.equal(recordJobPeak("capture-parent",2*GiB,env,hostObservations(env)),undefined);
assert.equal(recordJobPeak("oracle-dependency-capture",6*GiB,env,hostObservations(env)),undefined);
const parent=await admitJob({key:"capture-parent",what:"capture parent"},{env});
const claims=()=>readdirSync(join(lineDir(env),STARTED_DIR,parent.id+".children")).length;
const failure=Error("fixture capture initialization failed");
const real=await import(${JSON.stringify(memory)});
mock.module(${JSON.stringify(memory)},{namedExports:{...real,MemoryRun:class{
  constructor(){
    assert.deepEqual(readStarted(lineDir(env)).map(job=>job.id),[parent.id]);
    assert.equal(claims(),1,"the capture is attached to its parent");
    throw failure;
  }
}}});
try{
  const {runDependencyBuild}=await import(${JSON.stringify(new URL('./oracle-dependencies.ts',import.meta.url).href)});
  await assert.rejects(runDependencyBuild(${JSON.stringify(fixture().cap('throws'))},"",env,undefined,()=>{}),error=>error===failure);
  assert.deepEqual(readStarted(lineDir(env)).map(job=>job.id),[parent.id]);
  assert.equal(claims(),0,"and released before the caller sees the failure");
}finally{
  parent.release();
  await parent.closed;
}
`));
  const result=spawnTest(process.execPath,['--experimental-test-module-mocks',script],{
    encoding:'utf8',env:ownMemoryEnv(join(root,'memory'),fixtureEnvironment(t)),
  });
  assert.equal(result.status,0,result.stdout+result.stderr);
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

// A snapshot binds the image its capability names, never the step or run that
// owns its telemetry: the gate rewrites those per step (#1695).
test('a capture identity binds every image field, no attribution field, and refuses an unclassified one',async()=>{
  const f=fixture(),cap=f.cap('identity');await f.cold(cap);
  const sealed=await f.seal(cap),parent={...cap,parentImage:sealed};
  for(const subject of [cap,sealed,parent]){
    const raw=JSON.stringify(subject),identity=dependencyCaptureIdentity(raw);
    assert.deepEqual(Object.keys(subject).filter(field=>!Object.hasOwn(DEPENDENCY_CAPABILITY_FIELDS,field)),[],'every field of a real capability is classified');
    // Key order is not identity: the gate and a nested environment spread the capability.
    assert.equal(dependencyCaptureIdentity(JSON.stringify(Object.fromEntries(Object.entries(subject).reverse()))),identity);
    for(const [field,kind] of Object.entries(DEPENDENCY_CAPABILITY_FIELDS)){
      const changed=JSON.stringify({...subject,[field]:field==='parentImage'?{...sealed,source:'/changed'}:{changed:field}});
      if(kind==='attribution')assert.equal(dependencyCaptureIdentity(changed),identity,field+' is attribution');
      else assert.notEqual(dependencyCaptureIdentity(changed),identity,field+' is image');
    }
    assert.equal(dependencyCaptureIdentity(JSON.stringify({...subject,ownerStep:'jvm'})),dependencyCaptureIdentity(JSON.stringify({...subject,ownerStep:'program-oracles'})));
    assert.throws(()=>dependencyCaptureIdentity(JSON.stringify({...subject,heapBytes:1})),/capability field is not classified as image or attribution: heapBytes/);
  }
  // The parent image is projected in turn: its own attribution is not bound either.
  assert.equal(dependencyCaptureIdentity(JSON.stringify({...parent,parentImage:{...sealed,ownerStep:'jvm',admission:{kind:'gate'}}})),dependencyCaptureIdentity(JSON.stringify(parent)));
  assert.notEqual(dependencyCaptureIdentity(JSON.stringify({...parent,parentImage:{...sealed,sourceRevision:'0'.repeat(40)}})),dependencyCaptureIdentity(JSON.stringify(parent)));
  assert.throws(()=>dependencyCaptureIdentity(JSON.stringify({...parent,parentImage:{...sealed,heapBytes:1}})),/not classified as image or attribution: heapBytes/);
  // No capability is its own identity, distinct from any capability's.
  assert.equal(dependencyCaptureIdentity(undefined),dependencyCaptureIdentity(''));
  assert.notEqual(dependencyCaptureIdentity(undefined),dependencyCaptureIdentity(JSON.stringify(cap)));
});
