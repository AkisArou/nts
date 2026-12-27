import assert from 'node:assert/strict';
import {existsSync,mkdirSync,readFileSync,readlinkSync,symlinkSync,unlinkSync,writeFileSync,rmSync,renameSync} from 'node:fs';
import {join} from 'node:path';
import {test} from 'node:test';
import {createHash} from 'node:crypto';
import {OracleFilesystem} from '../differential/oracle-filesystem.ts';
import {LEGACY_OBSERVATION_ROW_BYTES,type FileObserverReceipt} from './file-input-observer.ts';
import {moduleGraph,type InputSnapshot} from './module-closure.ts';
import {captureReaderObservations} from './reader-observations.ts';
import {runtimeSubjectValidator,runtimeAssessmentScope,validateRustInputCapture} from './rust-input-validation.ts';
import type {RuntimeObservation,InputSubject} from './rust-test-inputs.ts';
import {gzipSync,gunzipSync} from 'node:zlib';
import {testScratch} from './test-scratch.ts';
import {readRustInputValidation,decodeRustInputSubject,rustInputReportPool} from './rust-input-report.ts';
import {durableRecordStream} from './durable-record.ts';
import type {RuntimeInputClaim} from './rust-input-claims.ts';

const basis:FileObserverReceipt={version:1,observedPath:'/observer',artifactPath:'/retained/observer',sha256:'0'.repeat(64),sourceSha256:'1'.repeat(64),abi:'linux-x86_64-v1'};
const snapshot=(files:string[]):InputSnapshot=>({files,ownedFiles:files,moduleFiles:[],hostFiles:[],placingFiles:files,stagingFiles:files,directories:[],optionalFiles:[],memberships:[],projectMatches:[],observations:[]});
const request=(cwd:string):RuntimeObservation=>({phase:'test-runtime',source:'crate/src/lib.rs',attempt:{id:'1',tid:1,tgid:1,ppid:0,birth:'1',parentBirth:'0'},
  cwd,args:['ffffffffffffff9c','0','0','0','0','0'],operation:'open',syscall:'openat',outcome:'unknown',image:1,canceled:false,subjects:[],probes:[]});
const subject=(root:string,name:string):InputSubject=>({kind:'path',arg:1,dirfdArg:0,name,raw:Buffer.from(name).toString('hex'),anchor:{kind:'cwd',path:root}});

test('a cached pure answer still crosses the live source-anchor fence on every assessment',t=>{
  const root=testScratch(t,'indexed-source-anchor'),old=root+'-original';writeFileSync(join(root,'file'),'declared');
  const validator=runtimeSubjectValidator(root,snapshot(['file']),{capturedIdentities:true});
  const file:InputSubject={kind:'descriptor',arg:0,fd:3,target:join(root,'file'),raw:Buffer.from(join(root,'file')).toString('hex')};
  const row={...request(root),operation:'descriptor',syscall:'fstat',args:['3','0','0','0','0','0']};
  assert.equal(validator.assess(row,file,basis).state,'claimed');assert.equal(validator.assess(row,file,basis).state,'claimed');
  assert.ok(validator.matchingStatistics().matchHits>0);
  renameSync(root,old);t.after(()=>rmSync(old,{recursive:true,force:true}));mkdirSync(root);writeFileSync(join(root,'file'),'replacement');
  assert.throws(()=>validator.assess(row,file,basis),/source anchor changed/);
});

test('a declared endpoint reached through an undeclared source alias remains uncovered',t=>{
  const root=testScratch(t,'runtime-validator');mkdirSync(join(root,'data'));writeFileSync(join(root,'data/target'),'target');
  symlinkSync('data/target',join(root,'alias'));
  const inputs=snapshot(['data/target']),validator=runtimeSubjectValidator(root,inputs),row=request(root);
  const direct=validator.assess(row,subject(root,'data/target'),basis);assert.equal(direct.state,'claimed');
  const aliased=validator.assess(row,subject(root,'alias'),basis);
  assert.equal(aliased.endpoint?.kind,'claimed');assert.equal(aliased.state,'uncovered');
  assert.ok(aliased.components.some(row=>row.observation.kind==='readlink'&&row.answer.kind==='uncovered'));
  assert.equal(aliased.outcome,'unknown');assert.equal(aliased.identityBasis,'current-source');
});

test('captured alias facts retain independent authority and a changed target invalidates it',t=>{
  const root=testScratch(t,'runtime-validator-facts');mkdirSync(join(root,'data'));
  for(const name of ['first','second'])writeFileSync(join(root,'data',name),name);
  symlinkSync('data/first',join(root,'alias'));
  const inputs=snapshot(['data/first','data/second']),filesystem=new OracleFilesystem();filesystem.readlink(join(root,'alias'));
  inputs.observations=captureReaderObservations(root,filesystem.captured()).map(row=>({reader:'entry.ts',protocol:'project',context:{entry:'<entry>',dataNamespaces:{}},...row}));
  const validator=runtimeSubjectValidator(root,inputs),row=request(root);
  assert.equal(validator.assess(row,subject(root,'alias'),basis).state,'claimed');
  unlinkSync(join(root,'alias'));symlinkSync('data/second',join(root,'alias'));assert.equal(readlinkSync(join(root,'alias')),'data/second');
  const changed=validator.assess(row,subject(root,'alias'),basis);
  assert.equal(changed.endpoint?.kind,'claimed','both endpoint files are declared');assert.equal(changed.state,'uncovered');
  assert.ok(changed.components.some(row=>row.observation.kind==='readlink'&&row.answer.kind==='uncovered'));
});

test('new captures retain their source endpoint after an alias or descriptor pathname is replaced',t=>{
  const root=testScratch(t,'captured-source-identity');mkdirSync(join(root,'data'));
  const first=join(root,'data/first'),second=join(root,'data/second'),alias=join(root,'alias');
  writeFileSync(first,'first');writeFileSync(second,'second');symlinkSync('data/first',alias);
  const observed:InputSubject={...subject(root,'alias'),kind:'path',arg:1,dirfdArg:0,name:'alias',raw:Buffer.from('alias').toString('hex'),anchor:{kind:'cwd',path:root},
    resolution:{state:'resolved',path:first,finalLink:true,components:[
      {path:root,kind:'directory',dev:'1',ino:'1'},
      {path:alias,kind:'symlink',dev:'1',ino:'2',link:'data/first'},
      {path:join(root,'data'),kind:'directory',dev:'1',ino:'3'},
      {path:first,kind:'file',dev:'1',ino:'4'},
    ]}};
  unlinkSync(alias);symlinkSync('data/second',alias);
  const inputs=snapshot(['data/second']),filesystem=new OracleFilesystem();filesystem.readlink(alias);
  inputs.observations=captureReaderObservations(root,filesystem.captured()).map(row=>({reader:'entry.ts',protocol:'project',context:{entry:'<entry>',dataNamespaces:{}},...row}));
  const row=request(root),legacy=runtimeSubjectValidator(root,inputs).assess(row,subject(root,'alias'),basis);
  assert.equal(legacy.identity?.path,second);assert.equal(legacy.identityBasis,'current-source');
  const captured=runtimeSubjectValidator(root,inputs,{capturedIdentities:true}).assess(row,observed,basis);
  assert.equal(captured.identityBasis,'capture-components');assert.equal(captured.identity?.path,first);assert.equal(captured.endpoint?.kind,'uncovered');
  assert.ok(captured.components.some(part=>part.observation.kind==='readlink'&&part.observation.value==='data/first'&&part.answer.kind==='uncovered'));
  unlinkSync(first);symlinkSync('second',first);
  const descriptor:InputSubject={kind:'descriptor',arg:0,fd:3,target:first,raw:Buffer.from(first).toString('hex')};
  const stat={...row,operation:'descriptor',syscall:'fstat',args:['3','0','0','0','0','0']};
  const fd=runtimeSubjectValidator(root,inputs,{capturedIdentities:true}).assess(stat,descriptor,basis);
  assert.equal(fd.identityBasis,'capture-descriptor');assert.equal(fd.identity?.path,first);assert.equal(fd.endpoint?.kind,'uncovered');
  const missing=runtimeSubjectValidator(root,inputs,{capturedIdentities:true}).assess(row,subject(root,'alias'),basis);
  assert.equal(missing.state,'uncovered');assert.equal(missing.identity,undefined);assert.match(missing.reason!,/capture-time.*unavailable/);
});

test('conservative component checks refuse introduced aliases and captured file or directory replacement',t=>{
  const root=testScratch(t,'conservative-validator-components');mkdirSync(join(root,'types/nested'),{recursive:true});writeFileSync(join(root,'reader.rs'),'');
  for(const name of ['first','second','nested/old'])writeFileSync(join(root,'types',name),name);
  const graph=moduleGraph({sourceRoot:root,declarations:new Map([['reader.rs',{imports:[],assets:[{kind:'conservative',path:'./types/'}]}]])});
  let inputs:InputSnapshot;try{inputs=graph.describe(['reader.rs']);}finally{graph.close();}
  const validator=runtimeSubjectValidator(root,inputs),row=request(root),assess=(name:string)=>validator.assess(row,subject(root,name),basis);
  assert.equal(assess('types/first').state,'claimed');assert.equal(assess('types/absent').state,'claimed','captured parent names prove the exact missing child');
  symlinkSync('first',join(root,'types/alias'));const introduced=assess('types/alias');assert.equal(introduced.state,'uncovered');
  assert.ok(introduced.components.some(row=>row.observation.kind==='readlink'&&row.answer.kind==='uncovered'));
  unlinkSync(join(root,'types/alias'));symlinkSync('second',join(root,'types/alias'));assert.equal(assess('types/alias').state,'uncovered');
  unlinkSync(join(root,'types/first'));symlinkSync('second',join(root,'types/first'));const file=assess('types/first');
  assert.equal(file.endpoint?.kind,'claimed');assert.equal(file.state,'uncovered','generic immutable bytes do not bypass the captured kind');
  rmSync(join(root,'types/nested'),{recursive:true});symlinkSync('.',join(root,'types/nested'));const directory=assess('types/nested/second');
  assert.equal(directory.endpoint?.kind,'claimed');assert.equal(directory.state,'uncovered','generic ancestor/directory claims do not bypass the captured kind');
});

test('a captured final negative through an alias differs from an intermediate or historical stop',t=>{
  const root=testScratch(t,'captured-final-negative');mkdirSync(join(root,'data'));symlinkSync('data',join(root,'alias'));
  const inputs=snapshot([]);inputs.optionalFiles=[{reader:'reader.rs',path:'data/missing',present:false,context:{entry:'<entry>',dataNamespaces:{}}}];
  const validator=runtimeSubjectValidator(root,inputs,{capturedIdentities:true}),row=request(root);
  const part:InputSubject={kind:'path',arg:1,dirfdArg:0,name:'alias/missing',raw:Buffer.from('alias/missing').toString('hex'),anchor:{kind:'cwd',path:root},
    resolution:{state:'missing',path:join(root,'data/missing'),finalLink:false,finalComponent:true,components:[
      {path:root,kind:'directory',dev:'1',ino:'1'},
      {path:join(root,'alias'),kind:'symlink',dev:'1',ino:'2',link:'data'},
      {path:join(root,'data'),kind:'directory',dev:'1',ino:'3'},
      {path:join(root,'data/missing'),kind:'missing',dev:'0',ino:'0'},
    ]}};
  const final=validator.assess(row,part,basis);assert.equal(final.identity?.path,join(root,'data/missing'));assert.equal(final.endpoint?.kind,'claimed');
  assert.equal(final.state,'uncovered','the alias still needs its independent declaration');
  for(const finalComponent of [false,undefined]){
    const changed:InputSubject=structuredClone(part);assert.ok(changed.kind==='path'&&changed.resolution&&changed.resolution.state!=='unavailable');changed.resolution.finalComponent=finalComponent;
    const result=validator.assess(row,changed,basis);assert.equal(result.endpoint?.kind,'uncovered');
    assert.match(result.endpoint?.kind==='uncovered'?result.endpoint.reason:'',/before its final component/);
  }
});

test('outside aliases resolve before classification while every external component stays explicit',t=>{
  const base=testScratch(t,'runtime-validator-outside'),root=join(base,'source'),outside=join(base,'outside');mkdirSync(root);mkdirSync(outside);
  writeFileSync(join(root,'target'),'owned');symlinkSync(join(root,'target'),join(outside,'alias'));
  const validator=runtimeSubjectValidator(root,snapshot(['target']));
  const name=join(outside,'alias'),absolute:InputSubject={kind:'path',arg:1,dirfdArg:0,name,raw:Buffer.from(name).toString('hex'),anchor:{kind:'absolute'}};
  const result=validator.assess(request(root),absolute,basis);
  assert.equal(result.identity?.path,join(root,'target'));assert.equal(result.endpoint?.kind,'claimed');assert.equal(result.state,'uncovered');
  assert.ok(result.components.some(row=>row.observation.path===outside&&row.answer.kind==='uncovered'));
  assert.ok(result.components.some(row=>row.observation.kind==='readlink'&&row.observation.path===name));
  const scope=runtimeAssessmentScope(root,result);assert.equal(scope.scope,'repository');
  assert.equal(scope.endpoint?.state,'claimed');assert.equal(scope.repositoryEndpointGaps,0);
  assert.ok(scope.externalComponentGaps>0,'external alias components remain independent of the repository endpoint');
});

test('report scope separates external endpoints, repository aliases and unresolved identities',t=>{
  const base=testScratch(t,'runtime-validation-report-scope'),root=join(base,'source'),outside=join(base,'outside');mkdirSync(root);mkdirSync(outside);
  writeFileSync(join(outside,'input'),'external bytes');symlinkSync(join(outside,'input'),join(root,'alias'));
  const validator=runtimeSubjectValidator(root,snapshot([])),assess=(name:string)=>{
    const requestSubject:InputSubject={kind:'path',arg:1,dirfdArg:0,name,raw:Buffer.from(name).toString('hex'),anchor:{kind:'absolute'}};
    return validator.assess(request(root),requestSubject,basis);
  };
  const direct=runtimeAssessmentScope(root,assess(join(outside,'input')));
  assert.equal(direct.scope,'external');assert.equal(direct.repositoryEndpointGaps,0);assert.equal(direct.repositoryComponentGaps,0);assert.equal(direct.externalEndpointGaps,1);
  const alias=runtimeAssessmentScope(root,assess(join(root,'alias')));
  assert.equal(alias.scope,'external');assert.ok(alias.repositoryComponentGaps>0,'an outside endpoint cannot hide its in-repository alias');
  const missing=runtimeAssessmentScope(root,assess(join(outside,'missing','tail')));
  assert.equal(missing.scope,'unresolved');assert.equal(missing.endpoint,undefined,'original outside spelling cannot classify a stopped identity');
  symlinkSync('loop',join(outside,'loop'));const cycle=assess(join(outside,'loop'));
  assert.match(cycle.reason!,/identity unresolved/);assert.ok(cycle.components.length>0,'partial component obligations survive identity failure');
  assert.equal(runtimeAssessmentScope(root,cycle).scope,'unresolved');
  const unknown=validator.assess(request(root),subject(root,'alias'),null);
  assert.equal(runtimeAssessmentScope(root,unknown).scope,'unresolved','unknown operation scope never defaults to external');
});

test('raw component order and current attempt cwd survive composition without lexical guessing',t=>{
  const root=testScratch(t,'runtime-validator-components');mkdirSync(join(root,'physical'));mkdirSync(join(root,'physical/child'));
  writeFileSync(join(root,'physical/target'),'physical');writeFileSync(join(root,'target'),'trap');symlinkSync('physical/child',join(root,'jump'));
  const inputs=snapshot(['physical/target']),filesystem=new OracleFilesystem();filesystem.readlink(join(root,'jump'));
  inputs.observations=captureReaderObservations(root,filesystem.captured()).map(row=>({reader:'entry.ts',protocol:'project',context:{entry:'<entry>',dataNamespaces:{}},...row}));
  const validator=runtimeSubjectValidator(root,inputs),result=validator.assess(request(root),subject(root,'jump/../target'),basis);
  assert.equal(result.spelling,root+'/jump/../target');assert.equal(result.identity?.path,join(root,'physical/target'));
  assert.equal(result.state,'uncovered','entering the alias target directory is an independent dependency before ..');
  filesystem.directoryExists(join(root,'physical/child'));
  inputs.observations=captureReaderObservations(root,filesystem.captured()).map(row=>({reader:'entry.ts',protocol:'project',context:{entry:'<entry>',dataNamespaces:{}},...row}));
  assert.equal(runtimeSubjectValidator(root,inputs).assess(request(root),subject(root,'jump/../target'),basis).state,'claimed');
  assert.equal(validator.assess(request(root),subject(root,'missing/../target'),basis).state,'uncovered');
  assert.equal(validator.assess(request(root),subject(root,'physical/target'),null).state,'uncovered');
});

test('coverage publication waits for the raw capture\'s completion and preserves named unknown requirements',async t=>{
  const root=testScratch(t,'runtime-validation-publication'),raw=join(root,'raw.gz'),output=join(root,'report.gz');
  const bytes=(text:string)=>({hex:Buffer.from(text).toString('hex'),error:0,truncated:false,null:false});
  const native=[{kind:'start',version:2,mechanism:'seccomp-user-notification',noNewPrivileges:true},{kind:'root-start',root:1},
    {kind:'attempt',id:'1',tid:1,tgid:1,ppid:0,birth:'1',parentBirth:'0',syscall:'openat',operation:'open',outcome:'unknown',
      canceled:false,factsComplete:true,args:['ffffffffffffff9c','0','0','0','0','0'],cwd:bytes(root),image:bytes('/fixture'),argvRead:false,argv:bytes(''),
      paths:[{arg:1,dirfdArg:0,value:bytes('input')}],dirfds:[{arg:0,fd:-100,target:bytes(root)}]},
    {kind:'root-exit',root:1,exit:0,signal:0},
    {kind:'complete',complete:true,root:1,entered:true,execErrno:0,exit:0,signal:0,attempts:1,errors:0,drainComplete:true,observerSignal:0}];
  writeFileSync(raw,gzipSync(native.map(row=>JSON.stringify(row)).join('\n')+'\n'));
  const target={source:'crate/src/lib.rs',name:'unit',kind:['test']},capture={raw,cwd:root,root,target:{package:'fixture',...target},observer:null};
  const targets=new Map([[target.source,{target:{...target,unitTests:true,doctests:false},snapshot:snapshot([])}]]);
  const result=await validateRustInputCapture({capture,targets,output});
  assert.equal(result.coverage,'incomplete');assert.equal(result.counts.gaps,1);
  assert.equal(result.repositoryCoverage,'unresolved');assert.equal(result.counts.unresolvedSubjects,1);
  const report:Record<string,unknown>[]=[];await readRustInputValidation(output,(row,resolve)=>{report.push(decodeRustInputSubject(row,resolve));});
  const attempt=report.find(row=>row.kind==='runtime-subject');assert.ok(attempt);assert.equal(attempt.outcome,'unknown');
  assert.equal(attempt.reason,'missing authenticated capture ABI');assert.equal(report.at(-1)?.coverage,'incomplete');
  assert.equal(report.at(-1)?.repositoryCoverage,'unresolved');assert.equal(report.at(-1)?.version,8);
  // Each mutant differs from the control raw in one record; none publishes.
  const write=(name:string,rows:unknown[])=>{const path=join(root,name+'.raw.gz');writeFileSync(path,gzipSync(rows.map(row=>JSON.stringify(row)).join('\n')+'\n'));return path;};
  for(const [name,rows] of [['unterminated',native.slice(0,-1)],['miscounted',[...native.slice(0,-1),{...native.at(-1),attempts:2}]],
    ['undrained',[...native.slice(0,-1),{...native.at(-1),drainComplete:false}]]] as const){
    const refused=join(root,name+'-report.gz');
    await assert.rejects(validateRustInputCapture({capture:{...capture,raw:write(name,[...rows])},targets,output:refused}),/incomplete census/,name);
    assert.equal(existsSync(refused),false,name+': rows matched before the raw completed cannot publish an accepted report');
  }
  await assert.rejects(validateRustInputCapture({capture:{...capture,target:{...capture.target,name:'different'}},targets,output:join(root,'different-target.gz')}),
    /Cargo artifact target mismatch/);
  await assert.rejects(validateRustInputCapture({capture,targets:new Map(),output:join(root,'missing-owner.gz')}),/runtime source has no Cargo declaration/);
  const wrongRoute=new Map([[target.source,{target:{...target,unitTests:false,doctests:true},snapshot:snapshot([])}]]);
  await assert.rejects(validateRustInputCapture({capture,targets:wrongRoute,output:join(root,'wrong-route.gz')}),/target does not own test-runtime/);
});

test('decision reports count discharged and setup attempts while retaining every unresolved subject',async t=>{
  const root=testScratch(t,'runtime-validation-retention'),raw=join(root,'raw.gz'),output=join(root,'report.gz');
  writeFileSync(join(root,'declared'),'input');
  const bytes=(text:string)=>({hex:Buffer.from(text).toString('hex'),error:0,truncated:false,null:false});
  const observer:FileObserverReceipt={...basis,observedPath:process.execPath,artifactPath:process.execPath,
    sha256:createHash('sha256').update(readFileSync(process.execPath)).digest('hex')};
  const attempts=['declared','undeclared'].map((name,i)=>({kind:'attempt',id:String(i+1),tid:1,tgid:1,ppid:0,birth:'1',parentBirth:'0',
    syscall:'openat',operation:'open',outcome:'unknown',canceled:false,factsComplete:true,args:['ffffffffffffff9c','0','0','0','0','0'],
    cwd:bytes(root),image:bytes(process.execPath),argvRead:false,argv:bytes(''),paths:[{arg:1,dirfdArg:0,value:bytes(name)}],dirfds:[{arg:0,fd:-100,target:bytes(root)}]}));
  const native=[{kind:'start',version:2,mechanism:'seccomp-user-notification',noNewPrivileges:true},{kind:'root-start',root:1},...attempts,
    {kind:'root-exit',root:1,exit:0,signal:0},
    {kind:'complete',complete:true,root:1,entered:true,execErrno:0,exit:0,signal:0,attempts:2,errors:0,drainComplete:true,observerSignal:0}];
  writeFileSync(raw,gzipSync(native.map(row=>JSON.stringify(row)).join('\n')+'\n'));
  const target={source:'crate/src/lib.rs',name:'unit',kind:['test']},capture={raw,cwd:root,root,target:{package:'fixture',...target},observer};
  const targets=new Map([[target.source,{target:{...target,unitTests:true,doctests:false},snapshot:snapshot(['declared'])}]]);
  const result=await validateRustInputCapture({capture,targets,output});
  assert.equal(result.counts.subjects,2);assert.equal(result.counts.claimed,1);assert.equal(result.counts.gaps,1);assert.equal(result.counts.reportedSubjects,1);
  const rows:Record<string,unknown>[]=[];
  await readRustInputValidation(output,(row,resolve)=>{rows.push(decodeRustInputSubject(row,resolve));});
  const retained=rows.filter(row=>row.kind==='runtime-subject');assert.equal(retained.length,1);
  assert.equal((retained[0]!.subject as InputSubject).kind,'path');
  assert.equal((retained[0]!.subject as Extract<InputSubject,{kind:'path'}>).name,'undeclared');
  const changed=gunzipSync(readFileSync(output)).toString().trim().split('\n').map(line=>JSON.parse(line));
  changed.at(-1).counts.claimed=0;
  const corrupt=join(root,'counts-mutant.gz');writeFileSync(corrupt,gzipSync(changed.map(row=>JSON.stringify(row)).join('\n')+'\n'));
  await assert.rejects(readRustInputValidation(corrupt,()=>{}),/discharge counts differ/);
  const setup={raw,cwd:root,root,observer};
  const setupOutput=join(root,'setup-report.gz'),setupResult=await validateRustInputCapture({capture:setup,targets:new Map(),output:setupOutput});
  assert.equal(setupResult.counts.setupAttempts,2);assert.equal(setupResult.counts.subjects,0);
  await readRustInputValidation(setupOutput,row=>{assert.notEqual(row.kind,'setup-attempt');assert.notEqual(row.kind,'runtime-subject');});
});

test('execution diagnostics distinguish bindings, continued images and unavailable vectors',async t=>{
  const root=testScratch(t,'runtime-exec-diagnostics'),raw=join(root,'raw.gz');
  const bytes=(text:string)=>({hex:Buffer.from(text).toString('hex'),error:0,truncated:false,null:false});
  const attempt=(id:number,image:string,exec?:{target:string;argv?:ReturnType<typeof bytes>;environment?:ReturnType<typeof bytes>})=>({
    kind:'attempt',id:String(id),tid:1,tgid:1,ppid:0,birth:'1',parentBirth:'0',syscall:exec?'execve':'openat',operation:exec?'exec':'open',
    outcome:'unknown',canceled:false,factsComplete:true,args:['0','0','0','0','0','0'],cwd:bytes(root),image:bytes(image),argvRead:false,argv:bytes(''),paths:[],dirfds:[],
    ...(exec?{exec:{source:'syscall-entry',target:bytes(exec.target),argv:exec.argv??bytes(exec.target+'\0'),...(exec.environment?{environment:exec.environment}:{})}}:{})});
  const rows=[attempt(1,'/first',{target:'/second',environment:bytes('K=V\0')}),attempt(2,'/second'),
    attempt(3,'/second',{target:'/second',environment:{...bytes('K=V'),truncated:true}}),attempt(4,'/second'),
    attempt(5,'/second',{target:'/absent',argv:{...bytes(''),error:14}}),attempt(6,'/second'),
    {...attempt(7,'/second',{target:'/third',environment:{...bytes(''),null:true}}),canceled:true}];
  const native=[{kind:'start',version:3,mechanism:'seccomp-user-notification',noNewPrivileges:true},{kind:'root-start',root:1},...rows,
    {kind:'root-exit',root:1,exit:0,signal:0},
    {kind:'complete',complete:true,root:1,entered:true,execErrno:0,exit:0,signal:0,attempts:rows.length,errors:0,drainComplete:true,observerSignal:0}];
  writeFileSync(raw,gzipSync(native.map(row=>JSON.stringify(row)).join('\n')+'\n'));
  const target={source:'crate/src/lib.rs',name:'unit',kind:['test']},capture={raw,cwd:root,root,target:{package:'fixture',...target},observer:null};
  const result=await validateRustInputCapture({capture,output:join(root,'report.gz'),
    targets:new Map([[target.source,{target:{...target,unitTests:true,doctests:false},snapshot:snapshot([])}]])});
  assert.deepEqual(result.executions,{requests:4,bound:1,unbound:3,canceled:1,unboundContinuedSameImage:2,unboundWithoutObservedContinuation:1,
    argv:{present:4,missing:0,truncated:0,unreadable:1,null:0,maxBytes:8},
    environment:{present:3,missing:1,truncated:1,unreadable:0,null:1,maxBytes:4}});
  assert.deepEqual(result.executionFacts.requests.map(row=>row.attempt),['1','3','5','7']);
  assert.deepEqual(result.executionFacts.requests.find(row=>row.attempt==='5')?.entry.argv,{...bytes(''),error:14});
  assert.deepEqual(result.executionFacts.images.find(row=>row.path==='/second')?.argvSource,{kind:'request',attempt:'1',state:'observed'});
});

test('a request\'s environment is read from the raw, then left behind',async t=>{
  const root=testScratch(t,'runtime-exec-environment'),raw=join(root,'raw.gz');
  const bytes=(text:string)=>({hex:Buffer.from(text).toString('hex'),error:0,truncated:false,null:false});
  const attempt=(id:number,image:string,exec?:{target:string})=>({
    kind:'attempt',id:String(id),tid:1,tgid:1,ppid:0,birth:'1',parentBirth:'0',syscall:exec?'execve':'openat',operation:exec?'exec':'open',
    outcome:'unknown',canceled:false,factsComplete:true,args:['0','0','0','0','0','0'],cwd:bytes(root),image:bytes(image),argvRead:false,argv:bytes(''),paths:[],dirfds:[],
    ...(exec?{exec:{source:'syscall-entry',target:bytes(exec.target),argv:bytes(exec.target+'\0'),environment:bytes('SECRET=written\0')}}:{})});
  const rows=[attempt(1,'/first',{target:'/second'}),attempt(2,'/second')];
  const native=[{kind:'start',version:3,mechanism:'seccomp-user-notification',noNewPrivileges:true},{kind:'root-start',root:1},...rows,
    {kind:'root-exit',root:1,exit:0,signal:0},
    {kind:'complete',complete:true,root:1,entered:true,execErrno:0,exit:0,signal:0,attempts:rows.length,errors:0,drainComplete:true,observerSignal:0}];
  writeFileSync(raw,gzipSync(native.map(row=>JSON.stringify(row)).join('\n')+'\n'));
  const target={source:'crate/src/lib.rs',name:'unit',kind:['test']},capture={raw,cwd:root,root,target:{package:'fixture',...target},observer:null};
  const targets=new Map([[target.source,{target:{...target,unitTests:true,doctests:false},snapshot:snapshot([])}]]);
  const result=await validateRustInputCapture({capture,output:join(root,'report.gz'),targets});
  assert.deepEqual(result.executionFacts.requests.map(row=>Object.keys(row.entry).sort()),[['argv','target']],'only what is read later is kept');
  // A capture asks only for the targets it is given: any other fails by name.
  await assert.rejects(validateRustInputCapture({capture,output:join(root,'unasked-report.gz'),targets:new Map()}),
    /runtime source has no Cargo declaration: crate\/src\/lib\.rs/);
});

test('one normalized report preserves every claim and component while repeated syscalls reference it once',async t=>{
  const root=testScratch(t,'runtime-report-pool'),path=join(root,'report.gz'),rows:Record<string,unknown>[]=[];
  const claims:RuntimeInputClaim[]=Array.from({length:100},(_,index)=>({role:'bytes',reader:'reader-'+index,path:'input-'+index}));
  const base=runtimeSubjectValidator(root,snapshot([])).assess(request(root),subject(root,'absent'),basis);
  const assessment={...base,endpoint:{kind:'claimed' as const,claims},components:[
    {observation:{kind:'runtimeKind' as const,path:root,value:'directory'},answer:{kind:'claimed' as const,claims}},
    {observation:{kind:'runtimeKind' as const,path:join(root,'absent'),value:null},answer:{kind:'uncovered' as const,reason:'exact negative'}},
  ]};
  const original={kind:'runtime-subject',...assessment,scope:runtimeAssessmentScope(root,assessment)};
  const pool=rustInputReportPool(async value=>{rows.push(value as Record<string,unknown>);});
  rows.push({kind:'validation-start',version:3});
  for(let index=0;index<100;index++)rows.push({kind:'runtime-subject',...await pool.subject({...assessment,scope:original.scope})});
  rows.push({kind:'validation-complete',version:3,complete:true});
  assert.ok(rows.filter(row=>row.kind==='validation-table').length<10);
  assert.ok(Buffer.byteLength(JSON.stringify(rows))<Buffer.byteLength(JSON.stringify(Array(100).fill(original)))/2);
  const write=async(file:string,values:unknown[])=>durableRecordStream(file,async append=>{for(const value of values)await append(JSON.stringify(value)+'\n');},{gzip:true});
  await write(path,rows);let count=0;
  await readRustInputValidation(path,(row,resolve)=>{
    if(row.kind!=='runtime-subject')return;
    const decoded=decodeRustInputSubject(row,resolve);assert.deepEqual(decoded,original);count++;
    // Rows share their table values: frozen, a consumer's change cannot reach the next row.
    assert.throws(()=>{(decoded.endpoint as {claims:RuntimeInputClaim[]}).claims[0]!.reader='consumer mutation';},TypeError);
  });assert.equal(count,100);
  const changed=structuredClone(rows),entry=changed.find(row=>row.kind==='validation-table')!;entry.value=['tampered'];
  const corrupt=join(root,'changed-table.gz');await write(corrupt,changed);
  await assert.rejects(readRustInputValidation(corrupt,()=>{}),/table hash/);
  const missing=structuredClone(rows),attempt=missing.find(row=>row.kind==='runtime-subject')!;attempt.components={state:'claimed',ref:'0'.repeat(64)};
  const absent=join(root,'missing-reference.gz');await write(absent,missing);
  await assert.rejects(readRustInputValidation(absent,()=>{}),/missing table reference/);
});

test('validation report versions keep the 256 KiB row bound at exactly the limit and plus one',async t=>{
  const root=testScratch(t,'validation-report-bounds');
  const counts=Object.fromEntries(['subjects','reportedSubjects','claimed','literals','gaps','probes','emittedExecutables','loaderProbes','setupAttempts',
    'ownedOutputs','buildArtifacts','buildScriptOutputs','hostEnvironment','buildNamespace','installedDependencies'].map(key=>[key,0]));
  const overhead=Buffer.byteLength(JSON.stringify({kind:'validation-table',key:'0'.repeat(64),value:''}));
  for(const version of [3,4,5,6])for(const extra of [0,1]){
    const value='x'.repeat(LEGACY_OBSERVATION_ROW_BYTES-overhead+extra),key=createHash('sha256').update(JSON.stringify(value)).digest('hex');
    const table={kind:'validation-table',key,value};assert.equal(Buffer.byteLength(JSON.stringify(table)),LEGACY_OBSERVATION_ROW_BYTES+extra);
    const rows=[{kind:'validation-start',version,retention:'uncovered-and-probes'},table,{kind:'validation-complete',version,complete:true,counts}];
    const file=join(root,'version-'+version+'-'+extra+'.gz');writeFileSync(file,gzipSync(rows.map(row=>JSON.stringify(row)).join('\n')+'\n'));
    if(extra)await assert.rejects(readRustInputValidation(file,()=>{}),/exceeds bounded row size/);
    else await readRustInputValidation(file,()=>{});
  }
});

test('validation publication retains its newline-inclusive 256 KiB bound',async t=>{
  const root=testScratch(t,'validation-publication-bound'),raw=join(root,'raw.gz');
  const fact=(text:string)=>({hex:Buffer.from(text).toString('hex'),error:0,truncated:false,null:false});
  const rows=[{kind:'start',version:2,mechanism:'seccomp-user-notification',noNewPrivileges:true},{kind:'root-start',root:1},
    {kind:'attempt',id:'1',tid:1,tgid:1,ppid:0,birth:'1',parentBirth:'0',syscall:'openat',operation:'open',outcome:'unknown',
      canceled:false,factsComplete:true,args:['ffffffffffffff9c','0','0','0','0','0'],cwd:fact(root),image:fact('/fixture'),argvRead:false,argv:fact(''),
      paths:[{arg:1,dirfdArg:0,value:fact('input')}],dirfds:[{arg:0,fd:-100,target:fact(root)}]},
    {kind:'root-exit',root:1,exit:0,signal:0},
    {kind:'complete',complete:true,root:1,entered:true,execErrno:0,exit:0,signal:0,attempts:1,errors:0,drainComplete:true,observerSignal:0}];
  writeFileSync(raw,gzipSync(rows.map(row=>JSON.stringify(row)).join('\n')+'\n'));
  const publish=async(source:string,output:string)=>{
    const target={source,name:'unit',kind:['test']},capture={raw,cwd:root,root,target:{package:'fixture',...target},observer:null};
    return validateRustInputCapture({capture,output,targets:new Map([[source,{target:{...target,unitTests:true,doctests:false},snapshot:snapshot([])}]])});
  };
  const baseline=join(root,'baseline.gz');await publish('s',baseline);
  const lines=gunzipSync(readFileSync(baseline)).toString().trimEnd().split('\n');
  const subject=lines.find(line=>(JSON.parse(line) as {kind:string}).kind==='runtime-subject');assert.ok(subject);
  const overhead=Buffer.byteLength(subject+'\n')-1;
  for(const extra of [0,1]){
    const output=join(root,'bound-'+extra+'.gz');
    const publishing=publish('s'.repeat(LEGACY_OBSERVATION_ROW_BYTES-overhead+extra),output);
    if(extra){await assert.rejects(publishing,/report row exceeds bounded row size/);assert.equal(existsSync(output),false);}
    else{
      await publishing;await readRustInputValidation(output,()=>{});
      const retained=gunzipSync(readFileSync(output)).toString().trimEnd().split('\n').find(line=>(JSON.parse(line) as {kind:string}).kind==='runtime-subject');
      assert.equal(Buffer.byteLength(retained+'\n'),LEGACY_OBSERVATION_ROW_BYTES);
    }
  }
});

test('version 6 and 7 reports as main wrote them still read; version 8 binds its prepared receipt at its start and its finished one at its end',async t=>{
  const root=testScratch(t,'validation-report-versions'),raw=join(root,'raw.gz'),output=join(root,'v8.gz');
  const fact=(text:string)=>({hex:Buffer.from(text).toString('hex'),error:0,truncated:false,null:false});
  writeFileSync(raw,gzipSync([{kind:'start',version:2,mechanism:'seccomp-user-notification',noNewPrivileges:true},{kind:'root-start',root:1},
    {kind:'attempt',id:'1',tid:1,tgid:1,ppid:0,birth:'1',parentBirth:'0',syscall:'openat',operation:'open',outcome:'unknown',
      canceled:false,factsComplete:true,args:['ffffffffffffff9c','0','0','0','0','0'],cwd:fact(root),image:fact('/fixture'),argvRead:false,argv:fact(''),
      paths:[{arg:1,dirfdArg:0,value:fact('input')}],dirfds:[{arg:0,fd:-100,target:fact(root)}]},
    {kind:'root-exit',root:1,exit:0,signal:0},
    {kind:'complete',complete:true,root:1,entered:true,execErrno:0,exit:0,signal:0,attempts:1,errors:0,drainComplete:true,observerSignal:0}].map(row=>JSON.stringify(row)).join('\n')+'\n'));
  const target={source:'crate/src/lib.rs',name:'unit',kind:['test']};
  await validateRustInputCapture({capture:{raw,cwd:root,root,target:{package:'fixture',...target},observer:null},output,
    targets:new Map([[target.source,{target:{...target,unitTests:true,doctests:false},snapshot:snapshot([])}]])});
  const rows=gunzipSync(readFileSync(output)).toString().trimEnd().split('\n').map(line=>JSON.parse(line) as Record<string,unknown>);
  const start=rows[0]!,end=rows.at(-1)!;
  assert.equal(start.kind,'validation-start');assert.equal(end.kind,'validation-complete');
  for(const row of [start,end]){assert.equal(row.version,8);assert.equal('index' in row,false);assert.equal('indexRowsSha256' in row,false);}
  assert.deepEqual(start.provenance,{build:null,prepared:null},'a capture with no replay receipts binds none');
  assert.equal(end.execution,null);
  const {kind,version,retention,provenance,...header}=start;void version;void provenance;
  // Main's version 7 bound the finished receipt at its start and nothing at its end.
  const {execution,...ended}=end;void execution;
  const v7=[{kind,version:7,retention,...header,provenance:{build:null,execution:null}},...rows.slice(1,-1),{...ended,version:7}];
  // Main's version 6 named its index in the header and the index rows' hash in the footer.
  const v6=[{kind,version:6,retention,index:raw.replace(/\.gz$/,'.index.jsonl.gz'),...header,provenance:{build:null,execution:null}},...rows.slice(1,-1),{...ended,version:6,indexRowsSha256:'0'.repeat(64)}];
  const legacy=(name:string,report:unknown[])=>{const file=join(root,name+'.gz');writeFileSync(file,gzipSync(report.map(row=>JSON.stringify(row)).join('\n')+'\n'));return file;};
  const read=async(file:string)=>{const decoded:Record<string,unknown>[]=[];await readRustInputValidation(file,(row,resolve)=>{decoded.push(decodeRustInputSubject(row,resolve));});return decoded;};
  const current=await read(output);
  for(const [name,report] of [['v7',v7],['v6',v6]] as const){
    const previous=await read(legacy(name,report));
    assert.equal(previous.length,current.length,name);
    assert.deepEqual(previous.slice(1,-1),current.slice(1,-1),name+': every subject row decodes the same under either version');
    assert.equal(previous.at(-1)?.repositoryCoverage,current.at(-1)?.repositoryCoverage,name);
  }
  await assert.rejects(readRustInputValidation(legacy('v9',[{...start,version:9},...rows.slice(1)]),()=>{}),/unsupported report version/);
});
