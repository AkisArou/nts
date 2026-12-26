import assert from 'node:assert/strict';
import {cpSync,existsSync,readFileSync,symlinkSync,writeFileSync,mkdirSync} from 'node:fs';
import {dirname,join} from 'node:path';
import {test} from 'node:test';
import {createHash} from 'node:crypto';
import {gzipSync,gunzipSync} from 'node:zlib';
import type {FileObserverReceipt} from './file-input-observer.ts';
import type {InputSnapshot} from './module-closure.ts';
import {validateRustInputCapture} from './rust-input-validation.ts';
import {readRustRuntimeManifest} from './rust-runtime-declarations.ts';
import {rustRuntimeInputGraph} from './rust-runtime-inputs.ts';
import {testScratch} from './test-scratch.ts';
import {fixtureEnvironment} from './test-environment.ts';
import {coverageOfCaptures,coverageOfReports,decide,describeCoverage,trackedFrom,trackedPaths,committedIgnores,MEMBERSHIP_PROBE,type TestReach,type ReachChange} from './rust-input-coverage.ts';
import {spawnTest,waitFor} from './test-wait.ts';
import {standIns} from './rust-input-coverage-pool-fixture.ts';
import {gitArguments} from './git-arguments/main.ts';
import {copyModuleClosure} from './module-closure-fixture.ts';
import {fixtureInput} from './reader-inputs/main.ts';
import {generatedJavaScript} from './generated-javascript.ts';
import {owingRulesByReach,targetsOwing,withReachBatch} from './owed.mjs';
import {membershipIndex} from './reader-metadata.ts';
import {removedProjectMatches} from './project-discovery.ts';
import {selectorFixture} from './selector-observations-fixture.ts';

const snapshot=(files:string[]):InputSnapshot=>({files,ownedFiles:files,moduleFiles:[],hostFiles:[],placingFiles:files,stagingFiles:files,directories:[],optionalFiles:[],memberships:[],projectMatches:[],observations:[]});
const bytes=(text:string)=>({hex:Buffer.from(text).toString('hex'),error:0,truncated:false,null:false});

/** One test binary that opens each named file relative to the repository;
 * those in `byChild` are opened only by a process the test binary started. */
async function opened(t:Parameters<typeof testScratch>[0],name:string,declared:string[],reads:string[],byChild:readonly string[]=[]){
  const root=testScratch(t,name),trace=join(root,'.trace');mkdirSync(trace);
  writeFiles(root,[...declared,...reads]);
  const target={source:'crate/tests/integration.rs',name:'integration',kind:['test']};
  const capture=tracedBinary(root,trace,0,target,reads,byChild);
  const targets=new Map([[target.source,{target:{...target,unitTests:true,doctests:false},snapshot:snapshot(declared)}]]);
  return {root,trace,capture,targets};
}
function writeFiles(root:string,files:readonly string[]){
  for(const file of files){
    const path=join(root,file);
    mkdirSync(dirname(path),{recursive:true});
    writeFileSync(path,file);
  }
}
/** The raw capture of test binary `index` of `target`, opening `reads`. */
function tracedBinary(root:string,trace:string,index:number,target:{source:string;name:string;kind:string[]},reads:readonly string[],byChild:readonly string[]=[]){
  const observer:FileObserverReceipt={version:1,observedPath:process.execPath,artifactPath:process.execPath,abi:'linux-x86_64-v1',
    sourceSha256:'1'.repeat(64),sha256:createHash('sha256').update(readFileSync(process.execPath)).digest('hex')};
  const attempts=reads.map((file,i)=>({kind:'attempt',id:String(i+1),...(byChild.includes(file)?{tid:2,tgid:2,ppid:1,birth:'2',parentBirth:'1'}:{tid:1,tgid:1,ppid:0,birth:'1',parentBirth:'0'}),
    syscall:'openat',operation:'open',outcome:'unknown',canceled:false,factsComplete:true,args:['ffffffffffffff9c','0','0','0','0','0'],
    cwd:bytes(root),image:bytes(process.execPath),argvRead:false,argv:bytes(''),paths:[{arg:1,dirfdArg:0,value:bytes(file)}],dirfds:[{arg:0,fd:-100,target:bytes(root)}]}));
  const native=[{kind:'start',version:2,mechanism:'seccomp-user-notification',noNewPrivileges:true},{kind:'root-start',root:1},...attempts,
    {kind:'root-exit',root:1,exit:0,signal:0},
    {kind:'complete',complete:true,root:1,entered:true,execErrno:0,exit:0,signal:0,attempts:attempts.length,errors:0,drainComplete:true,observerSignal:0}];
  const raw=join(trace,`binary-${index}.raw.gz`);
  writeFileSync(raw,gzipSync(native.map(row=>JSON.stringify(row)).join('\n')+'\n'));
  return {raw,cwd:root,root,target:{package:'fixture',...target},observer};
}

// Selection's answer, supplied: a change owes the tests only at these paths.
const none={present:()=>true,ignored:()=>new Set<string>()};
/** A reach that answers each change on its own: a commit owes what any of its changes does. */
const each=(rules:(change:ReachChange)=>string[]):TestReach=>changes=>[...new Set(changes.flatMap(rules))];
const reachOf=(owing:string[]):TestReach=>each(change=>owing.includes(change.path)?['a declared reader']:[]);
const probeTarget={source:'src/lib.rs',name:'fixture',kind:['lib']};
type ProbeQuery='stat'|'access'|'content'|'readlink';

/** A private observation stream with an exec request followed by the entered
 * image. Validation derives the binding from the raw before coverage sees it. */
async function probeReport(root:string,report:string,options:{image:string;args:string[];path:string;inputs:InputSnapshot;
  cargo?:boolean;queries?:ProbeQuery[];cwd?:string;argv0?:string}){
  const {image,args,path,inputs,cargo,queries=['stat'],cwd=root,argv0=image}=options;
  const observer:FileObserverReceipt={version:1,observedPath:process.execPath,artifactPath:process.execPath,abi:'linux-x86_64-v1',
    sourceSha256:'1'.repeat(64),sha256:createHash('sha256').update(readFileSync(process.execPath)).digest('hex')};
  const task={kind:'attempt',tid:1,tgid:1,ppid:0,birth:'1',parentBirth:'0',outcome:'unknown',canceled:false,factsComplete:true,
    cwd:bytes(cwd),argvRead:false,argv:bytes(''),dirfds:[],args:['0','0','0','0','0','0']};
  const requested={...task,id:'1',syscall:'execve',operation:'execute',image:bytes(process.execPath),
    paths:[{arg:0,dirfdArg:-1,value:bytes(image)}],exec:{source:'syscall-entry',target:bytes(image),
      argv:bytes([argv0,...args,''].join('\0')),environment:bytes('')}};
  const spelling=bytes(path);
  const native=[{kind:'start',version:3,mechanism:'seccomp-user-notification',noNewPrivileges:true},{kind:'root-start',root:1},requested,
    ...queries.map((query,index)=>query!=='content'?
      {...task,id:String(index+2),syscall:query,operation:'lookup',image:bytes(image),paths:[{arg:0,dirfdArg:-1,value:spelling}]}:
      {...task,id:String(index+2),syscall:'openat',operation:'open',image:bytes(image),paths:[{arg:1,dirfdArg:0,value:spelling}],
        args:['ffffffffffffff9c','0','0','0','0','0'],dirfds:[{arg:0,fd:-100,target:bytes(cwd)}]}),
    {kind:'root-exit',root:1,exit:0,signal:0},
    {kind:'complete',complete:true,root:1,entered:true,execErrno:0,exit:0,signal:0,attempts:queries.length+1,errors:0,drainComplete:true,observerSignal:0}];
  mkdirSync(report);
  const raw=join(report,'binary-0.raw.gz');
  writeFileSync(raw,gzipSync(native.map(row=>JSON.stringify(row)).join('\n')+'\n'));
  const target=probeTarget;
  const capture={raw,cwd:root,root,target:{package:'fixture',...target},observer};
  const targets=new Map([[target.source,{target:{...target,unitTests:true,doctests:false},snapshot:inputs}]]);
  const cargoPath=join(report,'artifacts.json'),cargoBytes=JSON.stringify({version:1,status:0,buildFinished:true,
    artifacts:[{reason:'compiler-artifact',filenames:[],executable:image}]});
  if(cargo)writeFileSync(cargoPath,cargoBytes);
  await validateRustInputCapture({capture,output:join(report,'binary-0.validation.jsonl.gz'),targets,
    ...(cargo?{build:{path:cargoPath,bytes:Buffer.byteLength(cargoBytes),sha256:createHash('sha256').update(cargoBytes).digest('hex')}}:{})});
}

test('GNU linker library-option readlink explains only the matching absence',async t=>{
  const work=testScratch(t,'rust-linker-option'),root=join(work,'source');
  const directory='compiler/codegen/c',candidate=directory+'/-lc',sibling=directory+'/-lm',linker='/usr/bin/ld';
  const declared=directory+'/harness.rs',inputs=snapshot([declared]);
  mkdirSync(join(root,directory),{recursive:true});
  writeFileSync(join(root,declared),'');
  const record=async(source:string,name:string,options:{image?:string;args?:string[];path?:string;queries?:ProbeQuery[]}={})=>{
    const {image=linker,args=['-lc'],path=candidate,queries=['readlink']}=options;
    const reports=join(work,name);
    await probeReport(source,reports,{image,argv0:linker,args,path:join(source,path),inputs,queries,cwd:join(source,directory)});
    return reports;
  };
  const cover=(source:string,reports:string,files:string[]=[],owing:string[]=[])=>coverageOfReports({
    root:source,reports,tracked:trackedFrom([declared,...files],{present:path=>existsSync(join(source,path)),ignored:()=>new Set()}),reach:reachOf(owing),
  });
  // The C integration capture records ld issuing readlink for the absolute -lc
  // pathname. GCC's plug-in passes the same candidate in a different argv form.
  const absent=await record(root,'absent');
  for(const [reports,argument] of [[absent,'-lc'],[await record(root,'pass-through',{args:['-plugin-opt=-pass-through=-lc']}),'-plugin-opt=-pass-through=-lc']] as const){
    const result=await cover(root,reports);
    assert.deepEqual(result.explained.map(row=>[row.path,row.requirements,row.probe]),[[candidate,['readlink'],{
      owner:'gnu-linker-library-option',path:join(root,candidate),argument,executable:linker,absent:true,
    }]]);
    assert.deepEqual(result.missed,[]);
  }
  const controls=[
    {name:'other-image',options:{image:'/usr/bin/clang'},path:candidate},
    {name:'other-query',options:{queries:['stat']},path:candidate},
    {name:'other-candidate',options:{path:sibling},path:sibling},
    {name:'mixed-queries',options:{queries:['readlink','stat']},path:candidate},
  ] satisfies {name:string;options:NonNullable<Parameters<typeof record>[2]>;path:string}[];
  for(const {name,options,path} of controls){
    const result=await cover(root,await record(root,name,options));
    assert.deepEqual(result.explained,[],name);
    assert.deepEqual(result.missed.map(row=>row.path),[path],name);
  }
  const populated=join(work,'populated');cpSync(root,populated,{recursive:true});
  writeFileSync(join(populated,candidate),'a regular file');
  const present=await record(populated,'present');
  const untracked=await cover(populated,present);
  assert.deepEqual(untracked.explained,[]);
  assert.deepEqual(untracked.missed,[]);
  assert.deepEqual(untracked.untracked.map(row=>[row.path,row.state,row.probe?.absent]),[[candidate,'untracked',false]]);
  const unreached=await cover(populated,present,[candidate]);
  assert.deepEqual(unreached.explained,[]);
  assert.deepEqual(unreached.missed.map(row=>row.path),[candidate]);
  const reached=await cover(populated,present,[candidate],[candidate]);
  assert.deepEqual(reached.explained,[]);
  assert.deepEqual(reached.missed,[]);
  assert.deepEqual(reached.reached.map(row=>[row.path,row.reachedBy]),[[candidate,'a declared reader']]);
  writeFileSync(join(root,candidate),'appeared after the capture');
  const replayed=await cover(root,absent);
  assert.deepEqual(replayed.explained,[]);
  assert.deepEqual(replayed.missed,[]);
  assert.deepEqual(replayed.untracked.map(row=>[row.path,row.state,row.probe?.absent]),[[candidate,'untracked',true]]);
});

test('Clang stdin file observations need coverage, including a symlink to an owned header',async t=>{
  const work=testScratch(t,'rust-stdin-probe'),root=join(work,'source'),path='<stdin>',header='include/existing.h';
  mkdirSync(join(root,'include'),{recursive:true});
  writeFileSync(join(root,header),'/* A declared header. */');
  const inputs=snapshot([header]);
  const check=async(source:string,name:string,files:string[])=>{
    const reports=join(work,name);
    await probeReport(source,reports,{image:'/toolchain/clang-23',args:['-cc1','-I',join(source,'include'),'-'],path,inputs});
    const tracked=trackedFrom(files,{present:path=>existsSync(join(source,path)),ignored:()=>new Set()});
    return coverageOfReports({root:source,reports,tracked,reach:reachOf([])});
  };
  const absent=await check(root,'absent',[header]);
  assert.deepEqual(absent.explained,[]);
  assert.deepEqual(absent.missed.map(row=>row.path),[path]);
  const populated=join(work,'populated');cpSync(root,populated,{recursive:true});
  symlinkSync(header,join(populated,path));
  const linked=await check(populated,'linked',[header,path]);
  assert.deepEqual(linked.explained,[]);
  assert.deepEqual(linked.missed.map(row=>[row.path,row.kind]),[[path,'component']]);
});

test('Clang stats within the same include directory require ordinary coverage',async t=>{
  const work=testScratch(t,'rust-include-search'),root=join(work,'source'),files=['include/existing.h'];
  mkdirSync(join(root,'include'),{recursive:true});
  const check=async(source:string,path:string,queries:('stat'|'content')[],extraFiles:string[]=[])=>{
    const reports=join(work,String(++run)),inputs=snapshot(files);
    await probeReport(source,reports,{image:'/toolchain/clang-23',args:['-cc1','-I',join(source,'include')],path,inputs,queries});
    const tracked=trackedFrom([...files,...extraFiles],{present:path=>existsSync(join(source,path)),ignored:()=>new Set()});
    return coverageOfReports({root:source,reports,tracked,reach:reachOf([])});
  };
  let run=0;
  for(const path of ['include/arpa','include/unrelated.h']){
    const result=await check(root,path,['stat']);
    assert.deepEqual(result.explained,[]);
    assert.deepEqual(result.missed.map(row=>row.path),[path]);
  }
  const populated=join(work,'populated');cpSync(root,populated,{recursive:true});
  const header='include/arpa/inet.h';
  mkdirSync(dirname(join(populated,header)));
  writeFileSync(join(populated,header),'/* A repository header shadows the host header. */');
  assert.match(describeCoverage(await check(populated,header,['content'],[header])).join('\n'),/include\/arpa\/inet\.h \(file, content/);
});

function readerFixture(t:Parameters<typeof testScratch>[0],name:string,assets:readonly object[],files:Record<string,string>){
  const work=testScratch(t,name),root=join(work,'source'),env=fixtureEnvironment(t);
  const manifestPath='tooling/gate/rust-runtime-inputs.json';
  const put=(path:string,body:string)=>{mkdirSync(dirname(join(root,path)),{recursive:true});writeFileSync(join(root,path),body);};
  put('Cargo.toml','[package]\nname="fixture"\nversion="0.0.0"\nedition="2021"\n');
  put('package.json','{"type":"module"}');
  put(probeTarget.source,'');
  put('tooling/gate/all.sh','#!/bin/sh\nif [ "$1" = --list ]; then printf "%s\\n" tests doctests tooling; exit; fi\nstep "tests" true\nstep "doctests" true\nstep "tooling" node tooling/fixture.test.ts\n');
  put('tooling/fixture.test.ts','');
  put('tooling/gate/run.mjs','');put('tooling/gate/tooling-test-exclusions.json','[]');
  for(const [path,body] of Object.entries(files))put(path,body);
  const declare=(source:string,assets:readonly object[])=>writeFileSync(join(source,manifestPath),
    JSON.stringify({version:1,targets:[{target:probeTarget,declarations:{imports:[],assets}}]}));
  declare(root,assets);
  for(const args of [['init','-q','-b','main'],['add','.'],['commit','-qm','own fixture inputs']]){
    const git=spawnTest('git',gitArguments(args),{cwd:root,env,encoding:'utf8'});assert.equal(git.status,0,git.stderr);
  }
  const declaredInputs=(source:string)=>{
    const graph=rustRuntimeInputGraph({sourceRoot:source,manifest:readRustRuntimeManifest(join(source,manifestPath)),
      inventory:[{...probeTarget,unitTests:true,doctests:true}]});
    try{return graph.describe(probeTarget.source).snapshot;}finally{graph.close();}
  };
  const select=(source:string,paths:readonly string[])=>{
    const code=`import {owingByReach} from ${JSON.stringify(new URL('./owed.mjs',import.meta.url).href)};
const paths=${JSON.stringify(paths)};
console.log(JSON.stringify(paths.map(path=>owingByReach([{path,added:true}],'tests',
  {acceptedRustRecordBlob:null,dependencyCatalog:null},${JSON.stringify(probeTarget.source)}))));`;
    const selected=spawnTest(process.execPath,['--input-type=module','-e',code],{cwd:source,env,encoding:'utf8'});
    assert.equal(selected.status,0,selected.stdout+selected.stderr);
    return JSON.parse(selected.stdout) as string[][];
  };
  return {work,root,declare,declaredInputs,select};
}

test('a CLI config needs a canonical reader and adding it owes its Rust target',async t=>{
  const fixture='tests/programs/fixture',config=fixture+'/tsconfig.json',candidate=fixture+'/nts.config.ts';
  const optional={kind:'optional-module',path:'../'+candidate};
  const {work,root,declare,declaredInputs,select}=readerFixture(t,'rust-cli-config',[optional],{
    [fixture+'/main.ts']:'export {}',
    [config]:JSON.stringify({compilerOptions:{types:[]},files:['main.ts']}),
  });
  const additions=[candidate,fixture+'/unrelated.ts'];
  const check=async(source:string,name:string,present=false)=>{
    const inputs:InputSnapshot={...declaredInputs(source),projectMatches:[{request:{kind:'config',path:config},files:[fixture+'/main.ts'],
      reader:probeTarget.source,context:{entry:'<entry>',dataNamespaces:{}}}]};
    const reports=join(work,name);
    await probeReport(source,reports,{image:'/cargo/nts',args:['check',fixture],path:candidate,inputs,cargo:true,queries:present?['stat','content']:['stat']});
    const tracked=trackedFrom(present?[candidate]:[],{present:path=>existsSync(join(source,path)),ignored:()=>new Set()});
    return coverageOfReports({root:source,reports,tracked,reach:reachOf([])});
  };
  const declared=await check(root,'declared');
  assert.deepEqual(declared.missed,[]);assert.deepEqual(declared.explained,[]);
  const [configRules,unrelatedRules]=select(root,additions);
  assert.ok(configRules?.includes('an input to what a gate step runs'),JSON.stringify(configRules));
  assert.deepEqual(unrelatedRules,[]);
  const unowned=join(work,'unowned');cpSync(root,unowned,{recursive:true});
  declare(unowned,[]);
  assert.deepEqual(select(unowned,additions),[[],[]]);
  const absent=await check(unowned,'absent');
  assert.deepEqual(absent.explained,[]);
  assert.deepEqual(absent.missed.map(row=>row.path),[candidate]);
  const populated=join(work,'populated');cpSync(unowned,populated,{recursive:true});
  writeFileSync(join(populated,candidate),"export default { tsconfig: './missing.json' }");
  assert.match(describeCoverage(await check(populated,'present',true)).join('\n'),/fixture\/nts\.config\.ts \(file, content\+metadata:stat/);
  declare(populated,[optional]);
  assert.deepEqual((await check(populated,'present-declared',true)).missed,[]);
});

test('CMake location and javac classpath inputs retain ordinary coverage and target reach',async t=>{
  const fixture='tests/programs/fixture',cmake=fixture+'/cmake',java=fixture+'/foreign',javaSource=java+'/String.java';
  const assets=[{kind:'optional-file',path:'../'+cmake},{kind:'conservative',path:'../'+java+'/'}];
  const {work,root,declare,declaredInputs,select}=readerFixture(t,'rust-tool-inputs',assets,{[fixture+'/main.ts']:'export {}'});
  const additions=[cmake,java,javaSource,fixture+'/unrelated.ts'];
  const [cmakeRules,javaRules,sourceRules,unrelatedRules]=select(root,additions);
  assert.ok(cmakeRules?.includes('an input to what a gate step runs'),JSON.stringify(cmakeRules));
  assert.ok(javaRules?.length,JSON.stringify(javaRules));
  assert.ok(sourceRules?.length,JSON.stringify(sourceRules));
  assert.deepEqual(unrelatedRules,[]);
  const unowned=join(work,'unowned');cpSync(root,unowned,{recursive:true});declare(unowned,[]);
  assert.deepEqual(select(unowned,additions),[[],[],[],[]]);
  const cases=[
    {name:'cmake',image:'/toolchain/cmake',argv0:'cmake',args:['--version'],path:'cmake',queries:['stat'] as const,
      candidate:cmake,added:cmake,body:'#!/bin/sh\nexit 0\n'},
    {name:'javac',image:'/toolchain/javac',argv0:'javac',args:['--release','8','Probe.java'],path:'./foreign',queries:['access'] as const,
      candidate:java,added:javaSource,body:'package foreign; public final class String {}'},
  ];
  for(const {name,candidate,added,body,queries,...probe} of cases){
    const check=async(source:string,phase:string,present=false)=>{
      const reports=join(work,name+'-'+phase);
      await probeReport(source,reports,{...probe,cwd:join(source,fixture),inputs:declaredInputs(source),
        ...(present?{path:added.slice(fixture.length+1),queries:['content']}:{queries:[...queries]})});
      const tracked=trackedFrom(present?[added]:[],{present:path=>existsSync(join(source,path)),ignored:()=>new Set()});
      return coverageOfReports({root:source,reports,tracked,reach:reachOf([])});
    };
    const missing=await check(unowned,'absent');
    assert.deepEqual(missing.explained,[]);
    assert.deepEqual(missing.missed.map(row=>row.path),[candidate]);
    assert.deepEqual((await check(root,'declared')).missed,[]);
    const populated=join(work,name+'-populated');cpSync(unowned,populated,{recursive:true});
    mkdirSync(dirname(join(populated,added)),{recursive:true});
    writeFileSync(join(populated,added),body,{mode:name==='cmake'?0o755:0o644});
    const present=await check(populated,'present',true);
    assert.deepEqual(present.missed.filter(row=>row.kind==='endpoint').map(row=>row.path),[added]);
    declare(populated,assets);
    const owned=await check(populated,'present-declared',true);
    assert.deepEqual(owned.missed.filter(row=>row.kind==='endpoint'),[]);
  }
});

test('a test that opens a tracked file no change to which owes the tests fails by name; its declared control passes',async t=>{
  const tracked=trackedFrom(['fixture.ts','data.json'],none);
  const undeclared=await opened(t,'coverage-undeclared',['fixture.ts'],['fixture.ts','data.json']);
  const result=await coverageOfCaptures({root:undeclared.root,captures:[{file:'binary-0.raw.gz',capture:undeclared.capture}],
    reports:join(undeclared.trace,'reports'),targets:undeclared.targets,tracked,reach:reachOf(['fixture.ts'])});
  assert.deepEqual(result.missed.map(gap=>[gap.path,gap.kind,gap.source]),[['data.json','endpoint','crate/tests/integration.rs']]);
  assert.match(describeCoverage(result).join('\n'),/data\.json \(file, content, test-runtime of crate\/tests\/integration\.rs/);
  // The control differs only in declaring the file it reads.
  const declared=await opened(t,'coverage-declared',['fixture.ts','data.json'],['fixture.ts','data.json']);
  const control=await coverageOfCaptures({root:declared.root,captures:[{file:'binary-0.raw.gz',capture:declared.capture}],
    reports:join(declared.trace,'reports'),targets:declared.targets,tracked,reach:reachOf(['fixture.ts','data.json'])});
  assert.deepEqual(control.missed,[]);assert.deepEqual(control.untracked,[]);
  assert.equal(control.captures[0]?.repositoryCoverage,'complete');
});

test('a read made only by a process the test started is the test\'s: undeclared, it fails by name',async t=>{
  const tracked=trackedFrom(['fixture.ts','child.json'],none);
  const undeclared=await opened(t,'coverage-child-undeclared',['fixture.ts'],['fixture.ts','child.json'],['child.json']);
  const result=await coverageOfCaptures({root:undeclared.root,captures:[{file:'binary-0.raw.gz',capture:undeclared.capture}],
    reports:join(undeclared.trace,'reports'),targets:undeclared.targets,tracked,reach:reachOf(['fixture.ts'])});
  assert.deepEqual(result.missed.map(gap=>[gap.path,gap.phase,gap.source]),[['child.json','test-runtime','crate/tests/integration.rs']]);
  assert.match(describeCoverage(result).join('\n'),/child\.json \(file, content, test-runtime of crate\/tests\/integration\.rs/);
  // The control differs only in declaring the file the child reads.
  const declared=await opened(t,'coverage-child-declared',['fixture.ts','child.json'],['fixture.ts','child.json'],['child.json']);
  const control=await coverageOfCaptures({root:declared.root,captures:[{file:'binary-0.raw.gz',capture:declared.capture}],
    reports:join(declared.trace,'reports'),targets:declared.targets,tracked,reach:reachOf(['fixture.ts','child.json'])});
  assert.deepEqual(control.missed,[]);assert.deepEqual(control.untracked,[]);
});

test('a package-local Rust test read needs its own declaration even when selection owes the target',async t=>{
  const path='tooling/fixture/data.json';
  const tracked=trackedFrom(['tooling/fixture/Cargo.toml',path],none);
  const reach=each(()=>['an unrelated rule owes every test']);
  const run=await opened(t,'coverage-package-read',[],[path]);
  const capture={file:'binary-0.raw.gz',capture:run.capture};
  const check=(targets:typeof run.targets,name:string)=>coverageOfCaptures({
    root:run.root,captures:[capture],reports:join(run.trace,name),targets,tracked,reach,
  });
  const missing=await check(run.targets,'undeclared');
  assert.deepEqual(missing.missed.map(gap=>[gap.path,gap.requirements]),[[path,['content']]]);
  assert.match(describeCoverage(missing).join('\n'),/tooling\/fixture\/data\.json .*unclaimed package-local Rust test input/);
  const target=run.capture.target.source;
  const declared=new Map(run.targets);
  declared.set(target,{...declared.get(target)!,snapshot:snapshot([path])});
  assert.deepEqual((await check(declared,'declared')).missed,[]);
  const doctest={...missing.missed[0]!,phase:'doctest-runtime'};
  assert.deepEqual(decide([doctest],tracked,reach).missed.map(gap=>gap.path),[path]);
});

test('an operation the validator cannot claim is still covered when a change to its path owes the tests',async t=>{
  const run=await opened(t,'coverage-reached',[],['data.json']);
  const result=await coverageOfCaptures({root:run.root,captures:[{file:'binary-0.raw.gz',capture:run.capture}],
    reports:join(run.trace,'reports'),targets:run.targets,tracked:trackedFrom(['data.json'],none),reach:reachOf(['data.json'])});
  assert.deepEqual(result.missed,[]);
  assert.deepEqual(result.reached.map(gap=>[gap.path,gap.reachedBy]),[['data.json','a declared reader']]);
  const again=await coverageOfReports({root:run.root,reports:join(run.trace,'reports'),tracked:trackedFrom(['data.json'],none),reach:reachOf([])});
  assert.deepEqual(again.missed.map(gap=>gap.path),['data.json'],'deciding from saved reports asks selection afresh');
});

test('a listed directory is reached only when adding and removing its entries owe the tests; a stat of one by a file beneath it',()=>{
  const tracked=trackedFrom(['cases/a/case.ts','cases/b/case.ts'],none);
  const candidate=(path:string,requirements:string[])=>({path,tracked:tracked.kind(path),kind:'endpoint' as const,source:'crate/src/lib.rs',phase:'test-runtime',requirements,reason:null});
  const owing=each(change=>change.path==='cases/a/case.ts'?['a declared file']:[]);
  const listed=decide([candidate('cases',['enumeration'])],tracked,owing);
  assert.deepEqual(listed.missed.map(gap=>gap.path),['cases'],'reading one member does not declare the listing');
  const membership=each(change=>change.added&&change.path==='cases/'+MEMBERSHIP_PROBE||change.deleted&&change.path.startsWith('cases/')?['a directory membership']:[]);
  assert.deepEqual(decide([candidate('cases',['enumeration'])],tracked,membership).missed,[]);
  // An addition alone is not the listing: removing an entry changes it too.
  const additions=each(change=>change.added&&change.path==='cases/'+MEMBERSHIP_PROBE?['a new member of the cases']:[]);
  const removal=decide([candidate('cases',['enumeration'])],tracked,additions);
  assert.deepEqual(removal.missed.map(gap=>[gap.path,gap.removal]),[['cases','cases/a']]);
  assert.match(describeCoverage({...removal,captures:[]}).join('\n'),/cases \(directory, enumeration, .*; removing cases\/a owes nothing\)/);
  // Removing an entry is one commit deleting everything under it: a rule that
  // the whole removal reaches answers it, though no single file's deletion does.
  const deep=trackedFrom(['cases/a/case.ts','cases/a/expect.txt'],none);
  const whole:TestReach=changes=>changes.some(change=>change.added)||changes.filter(change=>change.deleted).length===2?['the entry is gone']:[];
  assert.deepEqual(decide([{...candidate('cases',['enumeration']),tracked:deep.kind('cases')}],deep,whole).missed,[]);
  // One file's deletion that owes answers for its entry: the whole set, which
  // can only owe more, is never asked.
  const asked:number[]=[];
  const single:TestReach=changes=>{asked.push(changes.length);return changes.some(change=>change.added)||changes.some(change=>change.deleted&&change.path==='cases/a/case.ts')?['a declared file']:[];};
  assert.deepEqual(decide([{...candidate('cases',['enumeration']),tracked:deep.kind('cases')}],deep,single).missed,[]);
  assert.deepEqual(asked,[1,1],'the probe, then one deletion');
  const stat=decide([candidate('cases',['metadata:stat'])],tracked,owing);
  assert.deepEqual(stat.reached.map(gap=>[gap.path,gap.via]),[['cases','cases/a/case.ts']]);
  assert.deepEqual(decide([candidate('cases/b',['metadata:stat'])],tracked,owing).missed.map(gap=>gap.path),['cases/b']);
});

/** Five test binaries of four targets, of different sizes, reading files
 * some of which another binary reads too. */
async function tracedRun(t:Parameters<typeof testScratch>[0],name:string){
  const root=testScratch(t,name),trace=join(root,'.trace');mkdirSync(trace);
  const many=Array.from({length:400},(_,i)=>`data/many-${i}.json`);
  writeFiles(root,['shared.json','declared.json','a.json','b.json',...many]);
  const target=(crate:string)=>({source:crate+'/tests/integration.rs',name:'integration',kind:['test']});
  const binaries:[ReturnType<typeof target>,string[]][]=[
    [target('alpha'),['shared.json','declared.json',...many]],[target('beta'),['shared.json','a.json']],
    [target('gamma'),['b.json']],[target('alpha'),['a.json','shared.json']],[target('delta'),[...many.slice(0,50),'declared.json']]];
  const captures=[];
  for(const [index,[entry,reads]] of binaries.entries())captures.push({file:`binary-${index}.raw.gz`,capture:tracedBinary(root,trace,index,entry,reads)});
  const targets=new Map(binaries.map(([entry])=>[entry.source,{target:{...entry,unitTests:true,doctests:false},snapshot:snapshot(['declared.json'])}]));
  const tracked=trackedFrom(['shared.json','declared.json','a.json','b.json',...many.slice(0,10)],none);
  return {root,trace,captures,targets,tracked};
}

test('the captures validated at once decide exactly what they decide one at a time',async t=>{
  const run=await tracedRun(t,'coverage-width');
  const check=async(width:number)=>{
    const reports=join(run.trace,'reports-'+width);
    const result=await coverageOfCaptures({root:run.root,captures:run.captures,reports,targets:run.targets,tracked:run.tracked,reach:reachOf(['shared.json']),
      pool:{width,memoryBytes:Number.POSITIVE_INFINITY}});
    return {result:JSON.stringify(result),candidates:readFileSync(join(reports,'candidates.json'),'utf8'),
      reports:run.captures.map(({file})=>readFileSync(join(reports,file.replace(/\.raw\.gz$/,'.validation.jsonl.gz'))))};
  };
  // The serial loop this replaced: every capture against every declared target.
  const whole=join(run.trace,'reports-whole');mkdirSync(whole);
  const counts=[];
  for(const {file,capture} of run.captures){
    const checked=await validateRustInputCapture({capture,output:join(whole,file.replace(/\.raw\.gz$/,'.validation.jsonl.gz')),targets:run.targets});
    counts.push({file,target:capture.target.source,repositoryCoverage:checked.repositoryCoverage,counts:{...checked.counts}});
  }
  const reference=await coverageOfReports({root:run.root,reports:whole,tracked:run.tracked,reach:reachOf(['shared.json'])});
  const serial=await check(1),parallel=await check(4);
  assert.equal(parallel.result,serial.result);
  assert.equal(parallel.candidates,serial.candidates);
  assert.deepEqual(parallel.reports,serial.reports);
  assert.equal(parallel.result,JSON.stringify({...reference,captures:counts}),'the narrowed targets decide what the whole map did');
  assert.deepEqual(parallel.reports.map(report=>gunzipSync(report)),run.captures.map(({file})=>gunzipSync(readFileSync(join(whole,file.replace(/\.raw\.gz$/,'.validation.jsonl.gz'))))));
  const result=JSON.parse(serial.result) as Awaited<ReturnType<typeof coverageOfCaptures>>;
  assert.deepEqual(result.captures.map(row=>row.file),run.captures.map(row=>row.file));
  assert.ok(result.missed.some(gap=>gap.path==='a.json')&&result.reached.some(gap=>gap.path==='shared.json'),'the fixture decides both ways');
});

test('the coverage of a traced run holds as many captures at once as its width; a worker killed mid-capture fails it by name',async t=>{
  const run=await tracedRun(t,'coverage-at-once');
  // Stand-in workers hold every capture, so what is in flight is decided by
  // events: the real worker can finish a capture before its start is heard.
  const pool=standIns({hold:true});
  const coverage=coverageOfCaptures({root:run.root,captures:run.captures,reports:join(run.trace,'reports'),targets:run.targets,tracked:run.tracked,
    reach:reachOf([]),pool:{width:4,memoryBytes:Number.POSITIVE_INFINITY},create:pool.create});
  // A failed assertion still ends the stand-ins and settles the call.
  t.after(async()=>{await pool.stop();await coverage.catch(()=>{});});
  await waitFor('four captures in flight',()=>pool.started.length===4);
  assert.equal(pool.held().length,4,'as many captures at once as the width');
  const killed=pool.started[0]!;
  pool.kill(killed);
  await assert.rejects(coverage,new RegExp('rust-inputs coverage of '+killed.replace(/\./g,'\\.')+': its worker exited 1 before its result'));
  assert.equal(pool.exited.length,pool.workers.length,'no worker outlives the coverage call');
});

test('an undeclared read of present untracked bytes is reported, never owed: no commit can change it',async t=>{
  const run=await opened(t,'coverage-untracked',[],['scratch.out']);
  const result=await coverageOfCaptures({root:run.root,captures:[{file:'binary-0.raw.gz',capture:run.capture}],
    reports:join(run.trace,'reports'),targets:run.targets,tracked:trackedFrom([],none),reach:reachOf([])});
  assert.deepEqual(result.missed,[]);
  assert.deepEqual(result.untracked.map(gap=>[gap.path,gap.state]),[['scratch.out','untracked']]);
});

test('a content read is decided by the least-owing edit of the bytes; any other read by an edit in place',()=>{
  const tracked=trackedFrom(['crate/src/lib.rs'],none);
  const candidate=(requirements:string[])=>({path:'crate/src/lib.rs',tracked:'file' as const,kind:'endpoint' as const,source:'crate/tests/integration.rs',phase:'test-runtime',requirements,reason:null});
  // The crate graph owes the tests for an edit, never for a comment alone.
  const graph=each(change=>change.least?[]:['a Rust compile input through Cargo']);
  const content=decide([candidate(['content'])],tracked,graph);
  assert.deepEqual(content.missed.map(gap=>gap.path),['crate/src/lib.rs'],'a content read the crate graph alone reaches is missed');
  for(const requirement of ['metadata:stat','readlink'])
    assert.deepEqual(decide([candidate([requirement])],tracked,graph).missed,[],requirement+' is decided by an edit in place');
  assert.equal(decide([candidate(['metadata:stat','content'])],tracked,graph).missed.length,1,'a content read beside a stat is still a content read');
  // The control differs only in a declared byte reader.
  const declared=each(change=>change.least&&change.sameMode?['declared bytes read by crate/tests/integration.rs']:['a Rust compile input through Cargo']);
  assert.deepEqual(decide([candidate(['content'])],tracked,declared).reached.map(gap=>gap.reachedBy),['declared bytes read by crate/tests/integration.rs']);
});

test('a listing of the repository root is decided like any listed directory',()=>{
  const tracked=trackedFrom(['top.md','dir/a.ts'],none);
  const root={path:'',tracked:tracked.kind(''),kind:'endpoint' as const,source:'crate/src/lib.rs',phase:'test-runtime',requirements:['enumeration'],reason:null};
  assert.equal(root.tracked,'directory');
  const asked:string[]=[];
  const result=decide([root],tracked,each(change=>{asked.push((change.added?'+':change.deleted?'-':'')+change.path);return change.path==='top.md'?[]:['a rule'];}));
  assert.deepEqual(asked,['+'+MEMBERSHIP_PROBE,'-top.md']);
  assert.deepEqual(result.missed.map(gap=>[gap.path,gap.removal]),[['','top.md']]);
  assert.match(describeCoverage({...result,captures:[]}).join('\n'),/\(the repository root\) \(directory, enumeration/);
});

test('one coverage decision shares observations, deletion source and rules across questions',t=>{
  const root=testScratch(t,'coverage-session'),env=fixtureEnvironment(t);
  const entry=new URL('./rust-input-coverage.ts',import.meta.url);
  copyModuleClosure([fixtureInput(entry,{dataNamespaces:{}})],root);
  // The range's real Git source owner and coverage logic remain in place.
  // Mark the boundaries where the selector would derive and ask its graph.
  writeFileSync(join(root,'tooling/gate/owed.mjs'),generatedJavaScript(`
import assert from 'node:assert/strict';
import {existsSync} from 'node:fs';
import {join} from 'node:path';
export const sessions=[];
export function withReachBatch(trust,step,decide){
  assert.equal(step,'tests');
  const observed={trust,calls:[]};
  sessions.push(observed);
  return decide(changes=>{
    for(const change of changes){
      if(change.deleted)assert.ok(existsSync(join(trust.projectBase.tree,change.path)));
      observed.calls.push(change);
    }
    return ['session '+sessions.length];
  });
}
`));
  writeFiles(root,['cases/a','cases/b']);
  const git=(...args:string[])=>{
    const answer=spawnTest('git',gitArguments(args),{cwd:root,env,encoding:'utf8'});
    assert.equal(answer.status,0,answer.stderr);return answer.stdout.trim();
  };
  git('init','-q','-b','main');
  git('add','--','cases');git('commit','-qm','coverage deletion sources');
  const revision=git('rev-parse','HEAD');
  const result=spawnTest(process.execPath,['--input-type=module','-e',`
import assert from 'node:assert/strict';
import {existsSync} from 'node:fs';
import {decideCoverage,describeCoverage,trackedFrom} from './tooling/gate/rust-input-coverage.ts';
import {sessions} from './tooling/gate/owed.mjs';
const tracked=trackedFrom(['cases/a','cases/b'],{present:()=>true,ignored:()=>new Set()});
const candidates=['first.rs','second.rs'].map(source=>({
  path:'cases',tracked:'directory',kind:'endpoint',source,phase:'test-runtime',requirements:['enumeration'],reason:null,
}));
for(const index of [1,2]){
  const result=decideCoverage(process.cwd(),candidates,tracked,8);
  assert.equal(result.acceptedRevision,${JSON.stringify(revision)});
  assert.match(describeCoverage({...result,captures:[]}).join('\\n'),/accepted main at ${revision}/);
  assert.deepEqual(result.reached.map(row=>row.reachedBy),['session '+index,'session '+index]);
  assert.equal(sessions.length,index);
  const {trust,calls}=sessions.at(-1);
  assert.equal(trust.projectSlots,8);
  assert.equal(trust.acceptedRustRecordBlob,null);
  assert.equal(existsSync(trust.projectBase.tree),false);
  const paths=['cases/nts-rust-input-coverage-probe','cases/a','cases/b'];
  assert.deepEqual(calls.map(change=>change.path),[...paths,...paths]);
}
assert.notEqual(sessions[0].trust.projectBase.tree,sessions[1].trust.projectBase.tree);
`],{cwd:root,env,encoding:'utf8'});
  assert.equal(result.status,0,result.stderr);
});

test('a selector batch preserves overlapping project deletions and each directory membership change',t=>{
  const root=testScratch(t,'coverage-overlapping-deletions'),env=fixtureEnvironment(t);
  const left='docs/listing/child/left.md',right='docs/listing/child/right.md',matched='src/match.ts';
  const tracked=[left,right,matched,'tsconfig.json'];
  writeFiles(root,tracked);
  writeFileSync(join(root,matched),'export {};');
  writeFileSync(join(root,'tsconfig.json'),'{"compilerOptions":{"types":[]},"files":["src/match.ts"]}');
  const git=(...args:string[])=>{
    const answer=spawnTest('git',gitArguments(args),{cwd:root,env,encoding:'utf8'});
    assert.equal(answer.status,0,answer.stderr);
    return answer.stdout.trim();
  };
  git('init','-q','-b','main');
  git('add','--',...tracked);
  git('commit','-qm','coverage project and listing');
  const revision=git('rev-parse','HEAD');
  const observations=selectorFixture();
  const context={entry:'<entry>',dataNamespaces:{}};
  observations.graph.membershipIndex=membershipIndex(tracked);
  observations.graph.memberships.set('listing',{reader:'listing.ts',directory:'docs/listing',entries:[{name:'child',type:'directory'}],context,steps:new Set(['tests'])});
  observations.graph.projectMatches.set('project',{reader:'project.ts',request:{kind:'config',path:'tsconfig.json'},files:[matched],context,steps:new Set(['tests'])});
  observations.removedProjects=(rows,changes)=>removedProjectMatches(root,rows,changes,revision);
  const options={acceptedRustRecordBlob:null,projectBase:{tree:root,revision}};
  const remove=(path:string)=>({path,added:false,deleted:true});
  const questions=[
    [remove(left)],
    [remove(left),remove(right)],
    [remove(left),remove(matched)],
    [remove(right),{path:'docs/listing/child/added.md',added:true}],
  ];
  const individual=questions.map(changes=>targetsOwing(owingRulesByReach(changes,'tests',options,observations),'tests'));
  const batch=withReachBatch(options,'tests',reach=>questions.map(changes=>reach(changes)),observations);
  assert.deepEqual(batch,individual);
  assert.ok(!batch[0]?.includes('directory membership read by listing.ts'));
  assert.ok(batch[1]?.includes('directory membership read by listing.ts'));
  assert.ok(batch[2]?.includes('project matches read by project.ts'));
  assert.ok(!batch[3]?.includes('project matches read by project.ts'));
});

test('a lookup of an absent path a commit could add owes the tests on that addition; an ignored one is reported',()=>{
  const candidate=(path:string)=>({path,tracked:null,kind:'endpoint' as const,source:'crate/src/lib.rs',phase:'test-runtime',requirements:['metadata:stat'],reason:null});
  const absent={present:()=>false,ignored:(paths:readonly string[])=>new Set(paths.filter(path=>path.startsWith('node_modules/')))};
  const tracked=trackedFrom(['cases/a.ts'],absent);
  const unowed=decide([candidate('cases/a.d.ts'),candidate('node_modules/x/package.json')],tracked,()=>[]);
  assert.deepEqual(unowed.missed.map(gap=>gap.path),['cases/a.d.ts']);
  assert.deepEqual(unowed.untracked.map(gap=>[gap.path,gap.state]),[['node_modules/x/package.json','absent-ignored']]);
  const owed=decide([candidate('cases/a.d.ts')],tracked,each(change=>change.added&&change.path==='cases/a.d.ts'?['a new member of the cases']:[]));
  assert.deepEqual(owed.missed,[]);assert.equal(owed.reached[0]?.reachedBy,'a new member of the cases');
  // Crossing an absent directory toward another path is that path's question.
  const crossed=decide([{...candidate('cases/new'),kind:'component' as const,requirements:['component']}],tracked,()=>[]);
  assert.deepEqual(crossed.missed,[]);assert.deepEqual(crossed.untracked.map(gap=>gap.state),['absent-component']);
});

test('the ignored namespace is the commit\'s own tracked .gitignore rules; a host exclude never widens it',t=>{
  const root=testScratch(t,'coverage-ignores');
  const init=spawnTest('git',gitArguments(['init','-q',root]),{encoding:'utf8'});assert.equal(init.status,0,init.stderr);
  writeFileSync(join(root,'.gitignore'),'build/*\n!build/keep\n');mkdirSync(join(root,'nested'));writeFileSync(join(root,'nested','.gitignore'),'*.out\n');
  const add=spawnTest('git',gitArguments(['add','.gitignore','nested/.gitignore']),{cwd:root,encoding:'utf8'});assert.equal(add.status,0,add.stderr);
  // The repository's own excludes are this host's, not the commit's.
  writeFileSync(join(root,'.git','info','exclude'),'/local/\n');
  const ignored=trackedPaths(root).ignored(['build/x','build/keep','nested/a.out','local/y','other/z']);
  assert.deepEqual([...ignored].sort(),['build/x','nested/a.out']);
  // An untracked .gitignore is no commit's rule either, and a negation decides against.
  const output=['scratch/.gitignore','1','*','scratch/a','.gitignore','2','!keep','keep','','','','free',''].join('\0');
  assert.deepEqual([...committedIgnores(output,new Set(['.gitignore']))],[]);
  assert.throws(()=>committedIgnores('.gitignore\x001\x00x',new Set()),/unterminated/);
});

test('a test\'s open is reached only by a change that owes the target that opened it, not the step alone',()=>{
  const tracked=trackedFrom(['runtime/node/fs/fs.c'],none);
  const candidate=(source:string,phase='test-runtime')=>({path:'runtime/node/fs/fs.c',tracked:'file' as const,kind:'endpoint' as const,source,phase,requirements:['content'],reason:null});
  // The change owes the tests step, narrowed to the C backend's harness.
  const narrowed:TestReach=(changes,target)=>changes.some(change=>change.path==='runtime/node/fs/fs.c')&&(target===undefined||target==='compiler/codegen/c/tests/integration.rs')?['a Rust input']:[];
  assert.deepEqual(decide([candidate('compiler/codegen/c/tests/integration.rs')],tracked,narrowed).missed,[],'the target the change runs is reached');
  const cli=decide([candidate('tooling/cli/tests/integration.rs')],tracked,narrowed);
  assert.deepEqual(cli.missed.map(gap=>[gap.path,gap.source]),[['runtime/node/fs/fs.c','tooling/cli/tests/integration.rs']],'a target narrowed out is missed by name');
  // A read in the build's own setup phase belongs to the step, not a target.
  assert.deepEqual(decide([candidate('Cargo.toml','cargo-setup')],tracked,narrowed).missed,[]);
});
