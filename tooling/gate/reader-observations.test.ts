import assert from 'node:assert/strict';
import {chmodSync,mkdirSync,rmSync,symlinkSync,utimesSync,writeFileSync} from 'node:fs';
import {dirname,join} from 'node:path';
import {pathToFileURL} from 'node:url';
import {test,type TestContext} from 'node:test';
import {OracleFilesystem} from '../differential/oracle-filesystem.ts';
import {moduleGraph,type InputSnapshot,type ModuleDeclarations} from './module-closure.ts';
import {copyModuleClosure} from './module-closure-fixture.ts';
import {projectConfig} from './reader-inputs/main.ts';
import {captureReaderObservations,validateReaderSourceObservations,replayFixtureReaderObservations,NonPortableReaderObservation} from './reader-observations.ts';
import type {ReaderObservation} from './module-closure.ts';
import {testScratch} from './test-scratch.ts';
import {spawnTest} from './test-wait.ts';
import {gitArguments} from './git-arguments/main.ts';

function fixture(t:TestContext){
  const root=testScratch(t,'reader-observation'),source=join(root,'source'),destination=join(root,'destination');mkdirSync(source);
  const write=(path:string,text:string)=>{const file=join(source,path);mkdirSync(dirname(file),{recursive:true});writeFileSync(file,text);};
  write('package.json','{"type":"module"}');write('tsconfig.json','{"files":["src/main.ts"]}');
  write('src/main.ts',"import './helper.ts';import type {Value} from '../types.ts';export const value:Value=1;");
  write('src/helper.ts','export {};');write('types.ts','export type Value=number;');
  return {source,destination,write};
}
function snapshot(source:string,entries:Parameters<ReturnType<typeof moduleGraph>['describe']>[0]):InputSnapshot{
  const graph=moduleGraph({sourceRoot:source});
  try{return graph.describe(entries);}finally{graph.close();}
}

test('an exact non-directory negative replays only with its own unchanged regular blocking component',t=>{
  const f=fixture(t),blocker=join(f.source,'blocked'),path=join(blocker,'tsconfig.json');writeFileSync(blocker,'regular blocker');
  const filesystem=new OracleFilesystem();assert.equal(filesystem.fileExists(path),false);
  const facts=captureReaderObservations(f.source,filesystem.captured());
  const base=snapshot(f.source,['src/main.ts']),observations:ReaderObservation[]=facts.map(fact=>({reader:'src/main.ts',protocol:'project',context:{entry:'<entry>',dataNamespaces:{}},...fact}));
  const captured={...base,observations};validateReaderSourceObservations(captured,f.source);
  writeFileSync(blocker,'different bytes still block traversal');validateReaderSourceObservations(captured,f.source);
  const positive=structuredClone(captured);positive.observations.find(row=>row.observation.kind==='fileExists')!.observation.value=true;
  assert.throws(()=>validateReaderSourceObservations(positive,f.source),/ancestor is not an owned directory/);
  for(const change of ['reader','context'] as const){
    const foreign=structuredClone(captured),witness=foreign.observations.find(row=>row.observation.kind==='runtimeKind'&&row.observation.path===blocker)!;
    if(change==='reader')witness.reader='another.ts';else witness.context.entry='another.ts';
    assert.throws(()=>validateReaderSourceObservations(foreign,f.source),/ancestor is not an owned directory/,change+' cannot lend a blocker');
  }
  rmSync(blocker);mkdirSync(blocker);
  assert.throws(()=>validateReaderSourceObservations(captured,f.source),/runtimeKind changed/,'a directory invalidates the captured blocker even while the child stays absent');
  rmSync(blocker,{recursive:true});mkdirSync(join(f.source,'target'));symlinkSync('target',blocker);
  assert.throws(()=>validateReaderSourceObservations(captured,f.source),/ancestor is not an owned directory/,'a link cannot borrow the regular blocker fact');
});

test('a compiled root keeps its project facts beside a later host import, in either order',t=>{
  const f=fixture(t),project=projectConfig(pathToFileURL(join(f.source,'tsconfig.json')),'compiled-program');
  for(const entries of [[project],[project,'src/main.ts'],['src/main.ts',project]]){
    const both=snapshot(f.source,entries);
    assert.ok(both.moduleFiles.includes('src/helper.ts'));assert.ok(both.observations.some(row=>row.protocol==='project'));
  }
  const copied=copyModuleClosure([project],f.destination,{sourceRoot:f.source});
  assert.ok(copied.includes('tsconfig.json'));
});

test('source stat facts validate before copying and retain both non-portable destination values',t=>{
  const f=fixture(t),file=join(f.source,'src/main.ts');
  chmodSync(file,0o751);utimesSync(file,1234,1234);utimesSync(f.source,1234,1234);
  const base=snapshot(f.source,['src/main.ts']),filesystem=new OracleFilesystem();filesystem.stat(file);filesystem.stat(f.source);
  for(const observation of filesystem.captured()){
    const facts:InputSnapshot={...base,observations:[{reader:'src/main.ts',protocol:'project',context:{entry:'<entry>',dataNamespaces:{src:'a prefix is not data ownership'}},observation,causes:[]}]};
    validateReaderSourceObservations(facts,f.source);
    copyModuleClosure(['src/main.ts'],f.destination,{sourceRoot:f.source});
    assert.throws(()=>replayFixtureReaderObservations(facts,f.source,f.destination,new Set()),(error:unknown)=>{
      assert.ok(error instanceof NonPortableReaderObservation);assert.deepEqual(error.source,observation);
      assert.equal(error.destination.kind,'stat');assert.notDeepEqual(error.source.value,error.destination.value);
      assert.match(error.message,/source=.*\ndestination=/);return true;
    });
  }
});

test('private and production host visits retain their separate contexts in either order',t=>{
  const f=fixture(t);f.write('data/tool.ts','export {};');f.write('data/value.txt','production');
  f.write('child.ts',"import './data/tool.ts';");f.write('private.ts','export {};');f.write('production.ts',"import './child.ts';");
  for(const args of [['init','--quiet'],['add','.']]){
    const result=spawnTest('git',gitArguments(args),{cwd:f.source,encoding:'utf8'});assert.equal(result.status,0,result.stderr);
  }
  const declarations=new Map<string,ModuleDeclarations>([
    ['private.ts',{imports:[],assets:[{kind:'fixture' as const,path:'./child.ts',dataNamespaces:{data:'private fixture'}}]}],
    ['child.ts',{imports:['./data/tool.ts'],assets:[{kind:'data' as const,path:'./data/'}]}],
  ]);
  for(const entries of [['private.ts','production.ts'],['production.ts','private.ts']]){
    const graph=moduleGraph({sourceRoot:f.source,declarations});
    try{
      const value=graph.describe(entries),rows=value.directories.filter(row=>row.reader==='child.ts');
      assert.deepEqual(rows.map(row=>row.context?.entry??(row.fixture?.entry??'<entry>')).sort(),['<entry>','child.ts']);
      assert.ok(rows.some(row=>row.fixture?.owner==='private fixture'));
      assert.ok(value.files.includes('data/value.txt'),'the later production reader retains real data');
    }finally{graph.close();}
  }
});

function captured(root:string,filesystem:OracleFilesystem):ReaderObservation[]{
  return captureReaderObservations(root,filesystem.captured()).map(row=>({...row,reader:'reader.ts',protocol:'project',context:{entry:'<entry>',dataNamespaces:{}}}));
}

test('followed entries retain link type and target presence without child content sensitivity',t=>{
  const f=fixture(t);f.write('data/plain.md','ordinary');f.write('target.md','target');f.write('directory/child.md','child');
  const link=join(f.source,'data/link');symlinkSync('../target.md',link);
  const filesystem=new OracleFilesystem();
  filesystem.getAccessibleEntries(join(f.source,'data'));
  const rows=captured(f.source,filesystem);
  rmSync(link);symlinkSync('../directory',link);
  assert.deepEqual(new OracleFilesystem().getAccessibleEntries(join(f.source,'data')),{files:['plain.md'],directories:['link']});
  assert.throws(()=>validateReaderSourceObservations({...snapshot(f.source,['src/main.ts']),observations:rows},f.source),/filesystem (entries|readlink) changed/);
});

test('followed identities retain every alias and target while file/stat retain physical byte sensitivity',t=>{
  const f=fixture(t);f.write('target.md','target');
  symlinkSync('../relay',join(f.source,'data-alias')); // An unused dangling sibling is not an observation.
  symlinkSync('target.md',join(f.source,'relay'));symlinkSync('../relay',join(f.source,'src/alias'));
  const alias=join(f.source,'src/alias'),filesystem=new OracleFilesystem();filesystem.realpath(alias);filesystem.fileExists(alias);
  const rows=captured(f.source,filesystem);
  const bytes=new OracleFilesystem();bytes.readFile(alias);bytes.stat(alias);
  const byteRows=captured(f.source,bytes);
  for(const kind of ['file','stat'])assert.ok(byteRows.some(row=>row.observation.kind===kind&&row.observation.path===join(f.source,'target.md')),kind+' retains physical byte sensitivity');
  rmSync(join(f.source,'target.md'));
  for(const observation of filesystem.captured())assert.throws(()=>validateReaderSourceObservations({...snapshot(f.source,['src/main.ts']),observations:rows.filter(row=>row.observation.kind===observation.kind&&row.observation.path===observation.path)},f.source),/filesystem .* changed/);
});

test('missing and non-directory alias components retain negative facts and preserve loop errors',t=>{
  const f=fixture(t);mkdirSync(join(f.source,'data'));symlinkSync('../relay',join(f.source,'data/alias'));symlinkSync('missing/child.md',join(f.source,'relay'));
  const filesystem=new OracleFilesystem();filesystem.fileExists(join(f.source,'data/alias'));
  const rows=captured(f.source,filesystem);
  assert.ok(rows.some(row=>row.observation.kind==='runtimeKind'&&row.observation.path===join(f.source,'missing')&&row.observation.value===null));
  symlinkSync('cycle-b',join(f.source,'cycle-a'));symlinkSync('cycle-a',join(f.source,'cycle-b'));
  assert.throws(()=>new OracleFilesystem().fileExists(join(f.source,'cycle-a')),{code:'ELOOP'});
  assert.throws(()=>new OracleFilesystem().inputIdentity(join(f.source,'cycle-a'),f.source),/alias cycle/);
});

test('identity walks resolve parent components after following the preceding link',t=>{
  const f=fixture(t);f.write('physical/inner/member.md','member');f.write('physical/target.md','target');
  mkdirSync(join(f.source,'logical'));symlinkSync('../physical/inner',join(f.source,'logical/jump'));
  symlinkSync('logical/jump/../target.md',join(f.source,'alias'));
  const filesystem=new OracleFilesystem();assert.equal(filesystem.readFile(join(f.source,'alias')),'target');
  const rows=captured(f.source,filesystem);
  assert.ok(rows.some(row=>row.observation.kind==='readlink'&&row.observation.path===join(f.source,'logical/jump')));
  assert.ok(rows.some(row=>row.observation.kind==='file'&&row.observation.path===join(f.source,'physical/target.md')));
  assert.ok(!rows.some(row=>row.observation.kind==='file'&&row.observation.path===join(f.source,'logical/target.md')));
});

test('source ownership reuse stays inside a graph while fresh graphs remain live',t=>{
  const f=fixture(t);f.write('owned.ts','export {};');f.write('entry.ts',"import './owned.ts';");
  const graph=moduleGraph({sourceRoot:f.source});
  try{
    const first=graph.describe(['entry.ts']);assert.ok(first.moduleFiles.includes('owned.ts'));
    first.ownedFiles.length=0;
    assert.ok(graph.describe(['entry.ts','owned.ts']).ownedFiles.includes('owned.ts'));
  }finally{graph.close();}
  const outside=join(dirname(f.source),'outside.ts');writeFileSync(outside,'export {};');
  rmSync(join(f.source,'owned.ts'));symlinkSync(outside,join(f.source,'owned.ts'));
  assert.throws(()=>snapshot(f.source,['entry.ts']),/module is not an owned source file: owned.ts/);
});


