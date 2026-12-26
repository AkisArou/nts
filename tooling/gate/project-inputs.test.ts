import {gitArguments} from './git-arguments/main.ts';
import {fixtureEnvironment} from './test-environment.ts';
import {execFileSync} from 'node:child_process';
import assert from 'node:assert/strict';
import {chmodSync,mkdirSync,readFileSync,rmSync,writeFileSync,statSync,symlinkSync,utimesSync} from 'node:fs';
import {captureToolchain} from '../differential/oracle-toolchain.ts';
import {join,relative} from 'node:path';
import {createRequire} from 'node:module';
import {test} from 'node:test';
import {OracleFilesystem,validateHostObservations} from '../differential/oracle-filesystem.ts';
import {projectInputs,projectInputOwner} from './project-inputs.ts';
import {projectInputBatch} from './project-input-batch.ts';
import {testScratch} from './test-scratch.ts';
import {spawnTest} from './test-wait.ts';
import {moduleGraph,closeModuleGraphOwners,type InputSnapshot} from './module-closure.ts';
import {captureReaderObservations,readerObservationCapture,projectObservationCapture,validateReaderBatchObservations,validateReaderSourceObservations,readerObservationDependency,readerObservationIndex} from './reader-observations.ts';
import {copyModuleClosure} from './module-closure-fixture.ts';
import {fixtureInput,projectCatalogue,projectConfig,projectMembers} from './reader-inputs/main.ts';
import {generatedJavaScript} from './generated-javascript.ts';
import {ProgressBound} from './step-bound.ts';
import {readStepInstrument} from './step-result.ts';
import {fileURLToPath,pathToFileURL} from 'node:url';

function portableProjectSnapshot(snapshot:InputSnapshot):string{
  const generated=new Map<string,string>();
  for(const {capability}of snapshot.observations)if(capability?.kind==='generated-project')
    generated.set(capability.root, '<generated for '+capability.directory+'>');
  return JSON.stringify(snapshot,(_key,value:unknown)=>{
    if(typeof value==='string')for(const [root,name]of generated)
      if(value===root||value.startsWith(root+'/'))return name+value.slice(root.length);
    return value;
  });
}

test('one and multiple project lanes retain the same explicit, generated and optional inputs in reader order',t=>{
  const scratch=testScratch(t,'project-input-population'),root=join(scratch,'source'),temporaryParent=join(scratch,'projects');
  const put=(path:string,body:string)=>writeFileSync(join(root,path),body);
  for(const path of ['cases/explicit','cases/generated','cases/no-member','extras/present','extras/absent'])
    mkdirSync(join(root,path),{recursive:true});
  put('base.json','{"compilerOptions":{"types":[]}}');
  put('cases/explicit/tsconfig.json','{"extends":"../../base.json","files":["case.ts"]}');
  put('cases/explicit/case.ts','export const x = 1;');
  put('cases/generated/case.ts','export const y = 2;');
  put('cases/no-member/tsconfig.json','{"files":[]}');
  put('extras/present/tsconfig.json','{"extends":"../../base.json","files":["input.ts"]}');
  put('extras/present/input.ts','export const z = 3;');
  const url=(path:string)=>pathToFileURL(join(root,path));
  const members=projectMembers(url('cases/'),'','compiled-program',{member:'case.ts',defaultConfig:'../base.json',include:'directory'});
  const optional=projectMembers(url('extras/'),'','compiled-program',{optional:true});
  const repeated=projectConfig(url('cases/explicit/tsconfig.json'),'compiled-program');
  const snapshots=(slots?:number)=>{
    const batch=slots===undefined?undefined:projectInputBatch({source:root,dependencyCatalog:null,temporaryParent},slots);
    const graph=moduleGraph({sourceRoot:root,generatedTemporaryParent:temporaryParent,...(batch?{projectInputs:batch}:{})});
    try{return graph.withDescriptions(describe=>[describe([members,optional]),describe([repeated,members])]);}
    finally{graph.close();batch?.close();}
  };
  const serial=snapshots();
  assert.deepEqual(serial[0]?.projectMatches.map(match=>match.request.path),
    ['cases/explicit/tsconfig.json','extras/present/tsconfig.json','base.json']);
  assert.ok(serial[0]?.optionalFiles.some(row=>row.path==='cases/no-member/case.ts'&&!row.present));
  assert.ok(serial[0]?.placingFiles.includes('cases/generated/case.ts'));
  const expected=serial.map(portableProjectSnapshot);
  assert.deepEqual(snapshots(1).map(portableProjectSnapshot),expected);
  assert.deepEqual(snapshots(8).map(portableProjectSnapshot),expected);
});

test('project failures in different lanes are reported in population order',t=>{
  const scratch=testScratch(t,'project-input-failures'),root=join(scratch,'source'),temporaryParent=join(scratch,'projects');
  const put=(path:string,body:string)=>writeFileSync(join(root,path),body);
  for(const name of ['first','second'])mkdirSync(join(root,'cases',name),{recursive:true});
  put('cases/first/tsconfig.json','{"include":["none.ts"]}');
  put('cases/second/tsconfig.json','{"compilerOptions":{"module":"invalid"},"files":["case.ts"]}');
  put('cases/second/case.ts','export {};');
  const catalogue=projectCatalogue(pathToFileURL(join(root,'projects.tsv')),'./cases/','compiled-program');
  const reported=(slots:number)=>{
    const batch=projectInputBatch({source:root,dependencyCatalog:null,temporaryParent},slots);
    const graph=moduleGraph({sourceRoot:root,generatedTemporaryParent:temporaryParent,projectInputs:batch});
    try{graph.withDescriptions(describe=>describe([catalogue]));}
    catch(error){return String(error);}
    finally{graph.close();batch.close();}
    assert.fail('both projects fail');
  };
  for(const order of [['first','second'],['second','first']]){
    put('projects.tsv',order.map(name=>name+'\t-\t-\t-\t-\n').join(''));
    const serial=reported(1);
    assert.ok(serial.includes('/cases/'+order[0]+'/tsconfig.json'),serial);
    assert.equal(reported(2),serial);
  }
});

test('one project lane authenticates the native executable once for three Programs',t=>{
  const root=testScratch(t,'project-input-lane-installation');
  const entry=new URL('./project-input-batch.ts',import.meta.url);
  const record=readFileSync(new URL('../differential/oracle-toolchain.json',import.meta.url),'utf8');
  const {nativePackage,executable}=JSON.parse(record).platforms[process.platform+'-'+process.arch];
  const sdk=createRequire(createRequire(entry).resolve('typescript/package.json'));
  const compiler=join(sdk.resolve(nativePackage+'/package.json'),'..',executable);
  const names=['first','second','third'];
  for(const name of names){
    writeFileSync(join(root,`${name}.json`),JSON.stringify({compilerOptions:{types:[]},files:[`${name}.ts`]}));
    writeFileSync(join(root,`${name}.ts`),'export {};');
  }
  const probe=join(root,'probe.mjs');
  writeFileSync(probe,generatedJavaScript(`
import assert from 'node:assert/strict';
import {Hash} from 'node:crypto';
import {once} from 'node:events';
import fs from 'node:fs';
import {syncBuiltinESMExports} from 'node:module';
import {join} from 'node:path';
import {deserialize} from 'node:v8';
import {isMainThread,Worker} from 'node:worker_threads';
if (isMainThread) {
  const source=process.cwd();
  const jobs=${JSON.stringify(names)}.map(name=>({
    question:{request:{kind:'config',path:name+'.json'},compiled:false},file:join(source,name+'.bin')
  }));
  const lane=new Worker(new URL(import.meta.url),{workerData:{
    projectInputLane:true,source,temporaryParent:source,dependencyCatalog:null,jobs
  }});
  const [status]=await once(lane,'exit');
  assert.equal(status,0);
  for (const {question,file} of jobs) {
    const answer=deserialize(fs.readFileSync(file));
    assert.deepEqual(answer.value?.roots,[question.request.path.replace('.json','.ts')],answer.failure?.message);
  }
} else {
  const executableBytes=new WeakSet(),executableHashes=new WeakMap();
  let reads=0,hashes=0;
  const read=fs.readFileSync,update=Hash.prototype.update,digest=Hash.prototype.digest;
  fs.readFileSync=(path,...options)=>{
    const bytes=read(path,...options);
    if(path===${JSON.stringify(compiler)}){reads++;executableBytes.add(bytes);}
    return bytes;
  };
  // Count standalone executable digests. The package digest also includes these bytes.
  Hash.prototype.update=function(bytes,...options){
    executableHashes.set(this,!executableHashes.has(this)&&executableBytes.has(bytes));
    return update.call(this,bytes,...options);
  };
  Hash.prototype.digest=function(...options){
    if(executableHashes.get(this))hashes++;
    return digest.call(this,...options);
  };
  syncBuiltinESMExports();
  await import(${JSON.stringify(entry.href)});
  console.log(JSON.stringify({reads,hashes}));
}
`));
  const result=spawnTest(process.execPath,[probe],{cwd:root,env:fixtureEnvironment(t),encoding:'utf8'});
  assert.equal(result.status,0,result.stderr);
  assert.deepEqual(JSON.parse(result.stdout),{reads:1,hashes:1});
});

test('a progressing batch can finish after six wall minutes within the step budget',t=>{
  const root=testScratch(t,'project-input-batch-progress'),entry=new URL('./project-input-batch.ts',import.meta.url);
  const elapsed=360_000,clock=new ProgressBound({execution_s:5400,cpu_s:2*5400},0);
  clock.observe(0,undefined,{usageUsec:0,waitingUsec:0});
  clock.observe(elapsed/2,undefined,{usageUsec:10_000_000,waitingUsec:170_000_000});
  const finished=clock.observe(elapsed,undefined,{usageUsec:20_000_000,waitingUsec:340_000_000});
  assert.equal(finished.used_s,20);
  assert.equal(finished.expired,undefined);

  for(const name of ['first','second']){
    writeFileSync(join(root,`${name}.json`),JSON.stringify({compilerOptions:{types:[]},files:[`${name}.ts`]}));
    writeFileSync(join(root,`${name}.ts`),'export {};');
  }
  const probe=join(root,'probe.mjs');
  writeFileSync(probe,generatedJavaScript(`
import assert from 'node:assert/strict';
import childProcess from 'node:child_process';
import {syncBuiltinESMExports} from 'node:module';
const actual=childProcess.spawnSync;
childProcess.spawnSync=(command,args,options)=>{
  if(args[0]!==${JSON.stringify(fileURLToPath(entry))})return actual(command,args,options);
  // Run the real lanes to completion. Model the elapsed wall time at the
  // process boundary so the test needs neither CPU contention nor a sleep.
  const {timeout,...untimed}=options;
  const reply=actual(command,args,untimed);
  if(reply.status===0&&timeout>0&&timeout<${elapsed})
    return {...reply,status:null,signal:'SIGKILL',error:Object.assign(Error('batch exceeded the spawn timer'),{code:'ETIMEDOUT'})};
  return reply;
};
syncBuiltinESMExports();
const {projectInputBatch}=await import(${JSON.stringify(entry.href)});
const batch=projectInputBatch({source:process.cwd(),dependencyCatalog:null,temporaryParent:process.cwd()},2);
const names=['first','second'];
const questions=names.map(name=>({request:{kind:'config',path:name+'.json'},compiled:false}));
try {
  batch.prepare(questions);
  assert.deepEqual(questions.map(question=>batch.read(question,()=>assert.fail('a lane owes this reply')).roots),
    names.map(name=>[name+'.ts']));
} finally { batch.close(); }
`));
  const result=spawnTest(process.execPath,[probe],{cwd:root,env:fixtureEnvironment(t),encoding:'utf8'});
  assert.equal(result.status,0,result.stderr);
});

test('ENOSPC writing a project lane reply reaches the step receipt with its errno',t=>{
  const root=testScratch(t,'project-input-reply-disk'),entry=new URL('./project-input-batch.ts',import.meta.url);
  copyModuleClosure([fixtureInput(entry,{dataNamespaces:{}})],root);
  const batch=join(root,'tooling/gate/project-input-batch.ts');
  const before=readFileSync(batch,'utf8'),write='writeFileSync(file, serialize(answer),';
  assert.ok(before.includes(write));
  writeFileSync(batch,before.replace(write,`if (file.endsWith('/0.bin')) {
      throw Object.assign(Error('could not write '+file), {code:'ENOSPC', errno:-28, syscall:'write', path:file});
    }
    ${write}`));

  const probe=join(root,'probe.mjs'),receipt=join(root,'step-result.json');
  writeFileSync(probe,generatedJavaScript(`
import {projectInputBatch} from './tooling/gate/project-input-batch.ts';
import {runAsCommand} from './tooling/differential/command-entry/main.ts';
runAsCommand(import.meta.url, () => {
  const batch=projectInputBatch({source:process.cwd(),dependencyCatalog:null,temporaryParent:process.cwd()},2);
  try {
    batch.prepare(['a.json','b.json'].map(path=>({request:{kind:'config',path},compiled:true})));
  } catch (error) {
    if (error instanceof AggregateError) {
      const {code,errno,syscall,path}=error.errors[0];
      console.log(JSON.stringify({code,errno,syscall,path}));
    }
    throw error;
  } finally { batch.close(); }
});
`));
  const env={...fixtureEnvironment(t),NTS_GATE_STEP:'rust-inputs',NTS_GATE_STEP_ATTEMPT:'reply-write',NTS_GATE_STEP_RESULT:receipt};
  const result=spawnTest(process.execPath,[probe],{cwd:root,env,encoding:'utf8'});
  assert.equal(result.status,1,result.stderr);
  const instrument=readStepInstrument(receipt,'rust-inputs','reply-write');
  assert.equal(instrument?.kind,'disk-full',result.stderr);
  const {path,...error}=JSON.parse(result.stdout);
  assert.deepEqual(error,{code:'ENOSPC',errno:-28,syscall:'write'});
  assert.match(path,/project-input-batch-[^/]+\/0\.bin$/);
});

test('matching never narrows the same directory ordinary traversal in either acquisition order',t=>{
  const root=testScratch(t,'project-directory-promotion');mkdirSync(join(root,'src'));
  writeFileSync(join(root,'src/main.ts'),'export {};');
  writeFileSync(join(root,'matching.json'),'{"compilerOptions":{"types":[]},"include":["src/**/*.ts"]}');
  const matching=projectConfig(pathToFileURL(join(root,'matching.json')),'type-check');
  const ordinary='ordinary.rs';writeFileSync(join(root,ordinary),'');
  const owner=moduleGraph({sourceRoot:root,declarations:new Map([[ordinary,{imports:[],assets:[{kind:'conservative',path:'./src/'}]}]])});
  try{for(const entries of [[matching,ordinary],[ordinary,matching]]){
    const snapshot=owner.describe(entries),rows=snapshot.observations.filter(row=>row.observation.path===join(root,'src'));
    assert.ok(rows.some(row=>row.observation.kind==='entries'&&row.observationOnly),'matching retains its raw observation role');
    assert.ok(rows.some(row=>row.observation.kind==='runtimeEntries'&&!row.observationOnly),'ordinary traversal retains selection authority');
    assert.ok(rows.some(row=>row.observation.kind==='runtimeKind'&&!row.observationOnly),'shared metadata retains ordinary authority');
    assert.ok(readerObservationIndex(root,rows,snapshot.files).affected([{path:'src/new.md',added:true}]).size>0);
  }}finally{owner.close();}
});

for (const files of [[], ['main.ts']]) {
  test(`reference glob reads stay matching-only with ${files.length ? 'source roots' : 'an empty solution'}`, t => {
    const root = testScratch(t, 'reference-matching');
    const put = (path: string, text: string) => writeFileSync(join(root, path), text);
    mkdirSync(join(root, 'ref/deep'), { recursive: true });
    mkdirSync(join(root, 'outside'));
    put('tsconfig.json', JSON.stringify({
      compilerOptions: { types: [], module: 'esnext', moduleResolution: 'bundler' },
      files, references: [{ path: './ref/tsconfig.json' }],
    }));
    put('ref/tsconfig.json', JSON.stringify({
      compilerOptions: { types: [], composite: true },
      include: ['input*.ts'], exclude: ['input-excluded.ts'], references: [{ path: './deep/tsconfig.json' }],
    }));
    put('ref/deep/tsconfig.json', '{"compilerOptions":{"types":[],"composite":true},"include":["*.ts"]}');
    put('ref/input.ts', 'export const input = 1;');
    put('ref/deep/source.ts', 'export {};');
    put('main.ts', "import { input } from './ref/input'; import './ref/missing'; export const value = input;");
    put('outside/note.txt', 'module data');
    const reader = 'outside-reader.ts';
    put(reader, "import {readdirSync} from 'node:fs'; export const names=readdirSync(new URL('./outside/',import.meta.url));");
    const graph = moduleGraph({ sourceRoot: root, declarations: new Map([[reader, {
      imports: [], assets: [{ kind: 'conservative', path: './outside/' }],
    }]]) });
    try {
      const entry = projectConfig(pathToFileURL(join(root, 'tsconfig.json')), 'type-check');
      const before = graph.describe([entry, reader]);
      for (const dir of ['ref', 'ref/deep']) {
        assert.ok(before.observations.some(row => row.observation.kind === 'entries' &&
          row.observation.path === join(root, dir) && row.observationOnly), dir);
      }
      assert.ok(before.files.includes('ref/input.ts'));
      assert.ok(before.files.includes('ref/deep/source.ts'));
      const affected = readerObservationIndex(root, before.observations, before.files);
      const outside = before.observations.find(row => row.observation.kind === 'runtimeEntries' &&
        row.observation.path === join(root, 'outside'));
      assert.ok(outside && !outside.observationOnly);
      assert.ok(affected.affected([{ path: 'outside/added.txt', added: true }]).has(outside));

      if (files.length) {
        const inputs = projectInputs([{ kind: 'config', path: 'tsconfig.json' }], root);
        assert.deepEqual(inputs.modules.find(row => row.path === 'main.ts')?.imports, ['ref/input.ts']);
        const failed = before.observations.find(row => row.observation.kind === 'fileExists' &&
          row.observation.path === join(root, 'ref/missing.ts') && row.observation.value === false);
        assert.ok(failed && !failed.observationOnly);
        assert.ok(affected.affected([{ path: 'ref/missing.ts', added: true }]).has(failed));
      }

      for (const path of ['ref/input-new.ts', 'ref/input-excluded.ts', 'ref/other.ts', 'ref/missing.ts'])
        put(path, 'export {};');
      const after = graph.describe([entry, reader]);
      assert.ok(after.files.includes('ref/input-new.ts'));
      assert.equal(after.files.includes('ref/missing.ts'), files.length > 0);
      for (const path of ['ref/input-excluded.ts', 'ref/other.ts']) {
        assert.ok(!after.files.includes(path), path);
        assert.equal(affected.affected([{ path, added: true }]).size, 0, path);
      }
    } finally { graph.close(); }
  });
}

test('a project can reuse a glob listing for ordinary wildcard type discovery', t => {
  const root = testScratch(t, 'reference-type-roots');
  mkdirSync(join(root, 'ref/ambient'), { recursive: true });
  writeFileSync(join(root, 'ref/ambient/index.d.ts'), 'declare const ambientValue: number;');
  writeFileSync(join(root, 'ref/input.ts'), 'export {};');
  writeFileSync(join(root, 'main.ts'), 'export const value = ambientValue;');
  writeFileSync(join(root, 'ref/tsconfig.json'), '{"compilerOptions":{"types":[],"composite":true},"include":["*.ts"]}');
  for (const references of [[], [{ path: './ref/tsconfig.json' }]]) {
    writeFileSync(join(root, 'tsconfig.json'), JSON.stringify({
      compilerOptions: { types: ['*'], typeRoots: ['./ref'] }, files: ['main.ts'], references,
    }));
    const entries = [{ kind: 'config' as const, path: 'tsconfig.json' }];
    // In the first arm the matching config is a separate entry, outside the
    // Program's reference graph, even though both read the same directory.
    if (!references.length) entries.unshift({ kind: 'config', path: 'ref/tsconfig.json' });
    const inputs = projectInputs(entries, root);
    assert.ok(inputs.modules.some(row => row.path === 'ref/ambient/index.d.ts'));
    const listing = inputs.readerInputs.find(row => row.observation.kind === 'entries' && row.observation.path === join(root, 'ref'));
    assert.ok(listing && !listing.observationOnly);
  }
});

test('compiled Programs retain the emitter nearest-config probes while type checks keep the declared config',t=>{
  const root=testScratch(t,'project-nearest-owner');mkdirSync(join(root,'src'));
  writeFileSync(join(root,'package.json'),'{"type":"module"}');writeFileSync(join(root,'tsconfig.json'),'{"compilerOptions":{"types":[]},"include":["src/*.ts"]}');
  writeFileSync(join(root,'src/main.ts'),'export {};');
  const config=pathToFileURL(join(root,'tsconfig.json')),owner=moduleGraph({sourceRoot:root});
  try{
    const filesystem=new OracleFilesystem();assert.equal(filesystem.projectFor(join(root,'src/main.ts')),join(root,'tsconfig.json'));
    const checked=owner.describe([projectConfig(config,'type-check')]),compiled=owner.describe([projectConfig(config,'compiled-program')]);
    const path=join(root,'src/tsconfig.json'),probe=compiled.observations.filter(row=>row.observation.kind==='fileExists'&&row.observation.path===path);
    assert.equal(probe.length,1);assert.equal(probe[0]!.observation.value,false);assert.equal(probe[0]!.observationOnly,undefined);
    assert.equal(readerObservationIndex(root,checked.observations,checked.files).affected([{path:'src/tsconfig.json',added:true}]).size,0);
    assert.ok(readerObservationIndex(root,compiled.observations,compiled.files).affected([{path:'src/tsconfig.json',added:true}]).has(probe[0]!));
    writeFileSync(path,'{"compilerOptions":{"types":[]},"files":["main.ts"]}');
    assert.equal(new OracleFilesystem().projectFor(join(root,'src/main.ts')),path);
    assert.throws(()=>validateReaderSourceObservations({...compiled,observations:probe},root),/fileExists changed: .*src\/tsconfig.json/);
    const changed=owner.describe([projectConfig(config,'compiled-program')]);assert.ok(changed.files.includes('src/tsconfig.json'));
    assert.ok(!owner.describe([projectConfig(config,'type-check')]).files.includes('src/tsconfig.json'));
  }finally{owner.close();}
});

test('compiled binding facts equal the union of Program and emitter answers, with all causes and conflicts retained',t=>{
  const root=testScratch(t,'project-binding-union');mkdirSync(join(root,'src'));
  writeFileSync(join(root,'package.json'),'{"type":"module"}');
  writeFileSync(join(root,'tsconfig.json'),'{"compilerOptions":{"types":[]},"include":["src/*.ts"]}');
  writeFileSync(join(root,'first.json'),'{"compilerOptions":{"types":[]},"include":["src/*.ts"]}');
  writeFileSync(join(root,'second.json'),'{"compilerOptions":{"types":[]},"files":["src/main.ts"]}');
  writeFileSync(join(root,'src/main.ts'),'export {};');
  const source=join(root,'src/main.ts'),config=join(root,'tsconfig.json');
  const program=projectInputs([{kind:'config',path:'first.json'},{kind:'config',path:'second.json'}],root),emitter=new OracleFilesystem();
  assert.equal(emitter.realpath(source),source);assert.equal(emitter.projectFor(source),config);emitter.readBytes(config);
  const separate=[captureReaderObservations(root,program.observations),captureReaderObservations(root,emitter.captured())];
  const key=(row:{observation:{kind:string;path:string}})=>JSON.stringify([row.observation.kind,row.observation.path]);
  const expected=new Map<string,{observation:(typeof separate)[number][number]['observation'];causes:Set<string>}>();
  for(const rows of separate)for(const row of rows){
    const previous=expected.get(key(row));if(previous)assert.deepEqual(row.observation.value,previous.observation.value);
    const merged=previous??{observation:row.observation,causes:new Set<string>()};
    for(const cause of row.causes)merged.causes.add(JSON.stringify(cause));expected.set(key(row),merged);
  }
  const owner=moduleGraph({sourceRoot:root});
  try{
    const snapshot=owner.describe(['first.json','second.json'].map(path=>projectConfig(pathToFileURL(join(root,path)),'compiled-program')));
    const rows=snapshot.observations.filter(row=>row.protocol==='project'&&!row.capability&&!row.environment&&!row.dependency&&!row.selectorOnly);
    assert.equal(rows.length,expected.size,'one typed fact per Program owner, with no answer discarded');
    assert.deepEqual(rows.map(key).sort(),[...expected.keys()].sort());
    for(const row of rows){const union=expected.get(key(row))!;assert.deepEqual(row.observation.value,union.observation.value);assert.deepEqual(row.causes.map(cause=>JSON.stringify(cause)).sort(),[...union.causes].sort());}
    const shared=rows.find(row=>row.observation.kind==='runtimeKind'&&row.observation.path===join(root,'src'))!;
    assert.ok(shared.causes.some(cause=>cause.kind==='entries'&&cause.path===join(root,'src')));
    assert.ok(shared.causes.some(cause=>cause.kind==='fileExists'&&cause.path===join(root,'src/tsconfig.json')));
    assert.equal(shared.observationOnly,undefined,'an actual emitter probe retains its ordinary authority');
    const conflicting=emitter.captured().map(row=>row.kind==='realpath'&&row.path===source?{...row,value:join(root,'elsewhere.ts')}:row);
    assert.throws(()=>captureReaderObservations(root,[...program.observations,...conflicting]),/realpath changed/);
  }finally{owner.close();}
});

test('a shared reader coalesces binding answers across Programs and retains every native query',t=>{
  const root=testScratch(t,'project-binding-owners');mkdirSync(join(root,'src'));
  writeFileSync(join(root,'package.json'),'{"type":"module"}');writeFileSync(join(root,'src/main.ts'),'export {};');
  const text='{"compilerOptions":{"types":[]},"include":["src/*.ts"]}';
  for(const name of ['tsconfig.json','first.json','second.json'])writeFileSync(join(root,name),text);
  const owner=moduleGraph({sourceRoot:root});
  try{
    const snapshot=owner.describe(['first.json','second.json'].map(path=>projectConfig(pathToFileURL(join(root,path)),'compiled-program')));
    const facts=snapshot.observations.filter(row=>row.observation.kind==='realpath'&&row.observation.path===join(root,'src/main.ts'));
    assert.equal(facts.length,1,'one reader/context owns one binding answer across its Programs');
    assert.deepEqual(snapshot.projectMatches.map(match=>match.request.path).sort(),['first.json','second.json']);
  }finally{owner.close();}
});

test('binding coalescing keeps distinct readers separate',t=>{
  const root=testScratch(t,'project-binding-readers');mkdirSync(join(root,'src'));
  writeFileSync(join(root,'package.json'),'{"type":"module"}');writeFileSync(join(root,'src/main.ts'),'export {};');
  for(const name of ['tsconfig.json','first.json','second.json'])writeFileSync(join(root,name),'{"compilerOptions":{"types":[]},"include":["src/*.ts"]}');
  for(const name of ['first.ts','second.ts'])writeFileSync(join(root,name),'export {};');
  const declarations=new Map(['first','second'].map(name=>[name+'.ts',{imports:[],assets:[{kind:'project-config' as const,path:'./'+name+'.json',role:'compiled-program' as const}]}]));
  const owner=moduleGraph({sourceRoot:root,declarations});
  try{
    const snapshot=owner.describe(['first.ts','second.ts']);
    const facts=snapshot.observations.filter(row=>row.observation.kind==='realpath'&&row.observation.path===join(root,'src/main.ts'));
    assert.deepEqual(facts.map(row=>row.reader).sort(),['first.ts','second.ts']);
    assert.equal(snapshot.projectMatches.length,2,'both native requests retain their readers');
  }finally{owner.close();}
});

test('reader capture has one canonical answer order when its Programs are acquired in reverse',t=>{
  const root=testScratch(t,'project-capture-order');mkdirSync(join(root,'src'));
  writeFileSync(join(root,'package.json'),'{"type":"module"}');writeFileSync(join(root,'src/main.ts'),'export {};');
  for(const name of ['tsconfig.json','first.json','second.json'])writeFileSync(join(root,name),'{"compilerOptions":{"types":[]},"include":["src/*.ts"]}');
  const entries=['first.json','second.json'].map(path=>projectConfig(pathToFileURL(join(root,path)),'compiled-program'));
  const owner=moduleGraph({sourceRoot:root});
  try{assert.deepEqual(owner.describe(entries),owner.describe([...entries].reverse()));}
  finally{owner.close();}
});

test('a snapshot capture unions causes, promotes config entries in either order and refuses a conflicting answer',t=>{
  const root=testScratch(t,'project-capture-causes');mkdirSync(join(root,'src'));writeFileSync(join(root,'src/main.ts'),'export {};');
  const filesystem=new OracleFilesystem(),directory=join(root,'src');filesystem.getAccessibleEntries(directory);
  const entries=filesystem.captured();
  for(const matchingFirst of [false,true]){
    const capture=readerObservationCapture(root);
    for(const matching of [matchingFirst,!matchingFirst])capture.add(entries,matching?new Set([directory]):new Set());
    const rows=capture.finish();
    assert.equal(rows.filter(row=>row.observation.kind==='entries').length,1);
    assert.ok(rows.every(row=>!row.observationOnly),'the actual ordinary read promotes every shared answer');
    assert.ok(rows.every(row=>row.causes.length===1&&row.causes[0]!.kind==='entries'&&row.causes[0]!.path===directory));
  }
  const capture=readerObservationCapture(root),path=join(root,'src/main.ts');
  capture.add([{kind:'fileExists',path,value:true}]);
  assert.throws(()=>capture.add([{kind:'fileExists',path,value:false}]),/fileExists changed/);
});

test('a compiled owner walk retains genuine ancestor config absences and refuses a positive external owner',t=>{
  const own=testScratch(t,'project-external-owner'),root=join(own,'source');mkdirSync(root);mkdirSync(join(root,'src'));
  writeFileSync(join(root,'package.json'),'{"type":"module"}');writeFileSync(join(root,'program.json'),'{"compilerOptions":{"types":[]},"files":["src/main.ts"]}');
  writeFileSync(join(root,'src/main.ts'),'export {};');const config=pathToFileURL(join(root,'program.json')),owner=moduleGraph({sourceRoot:root});
  try{
    const snapshot=owner.describe([projectConfig(config,'compiled-program')]),path=join(own,'tsconfig.json');
    const host=snapshot.observations.filter(row=>row.observation.path===path);assert.equal(host.length,2);
    assert.ok(host.every(row=>row.environment?.programs.some(program=>program.ownerLookups?.includes('src/main.ts'))));
    validateReaderSourceObservations(snapshot,root);
    const forged=structuredClone(snapshot);for(const row of forged.observations)if(row.environment)for(const program of row.environment.programs)delete program.ownerLookups;
    assert.throws(()=>validateReaderSourceObservations(forged,root),/host absence has no declared Program provenance/);
    const parent=join(own,'destination-parent'),destination=join(parent,'fixture');mkdirSync(parent);writeFileSync(join(parent,'tsconfig.json'),'{}');
    assert.throws(()=>copyModuleClosure([projectConfig(config,'compiled-program')],destination,{sourceRoot:root}),/fixture nearest-config ancestry differs/);
    rmSync(join(parent,'tsconfig.json'));
    assert.ok(copyModuleClosure([projectConfig(config,'compiled-program')],destination,{sourceRoot:root}).includes('src/main.ts'));
    writeFileSync(path,'{}');
    assert.throws(()=>owner.describe([projectConfig(config,'compiled-program')]),/nearest config is outside source/);
    assert.ok(owner.describe([projectConfig(config,'type-check')]).files.includes('src/main.ts'));
  }finally{owner.close();}
});

test('declared real Programs retain ancestor package absences as host provenance without repository reach',()=>{
  const root=fileURLToPath(new URL('../..',import.meta.url)),owner=moduleGraph({sourceRoot:root});
  try{
    for(const path of ['tests/workspace/apps/node/tsconfig.json','tests/workspace/tsconfig.solution.json','runtime/react/packages/react-reconciler/tsconfig.json']){
      const result=owner.describe([projectConfig(pathToFileURL(join(root,path)),'compiled-program')]);
      const host=result.observations.filter(row=>row.environment);
      assert.ok(host.length>0,path);
      const hostSnapshot={...result,observations:host};validateReaderSourceObservations(hostSnapshot,root);
      assert.ok(host.every(row=>row.protocol==='project'&&row.environment!.programs.some(program=>program.request.path===path)),path);
      assert.ok(host.some(row=>row.environment!.programs.some(program=>program.imports.some(usage=>path.startsWith('tests/')?usage.specifier==='@nts/scalars':usage.specifier.startsWith('shared/')))),path);
      assert.ok(host.every(row=>readerObservationDependency(root,row)===undefined),'host facts do not enter selector reach');
      const ambient=structuredClone(hostSnapshot);for(const row of ambient.observations)delete row.environment;
      assert.throws(()=>validateReaderSourceObservations(ambient,root),/reader observation needs an external capability/);
    }
  }finally{owner.close();}
});

test('an ancestor package path becoming an ordinary file invalidates an otherwise unchanged negative directory answer',t=>{
  const own=testScratch(t,'project-host-absence'),root=join(own,'source'),external=join(own,'node_modules');mkdirSync(root);
  writeFileSync(join(root,'tsconfig.json'),JSON.stringify({compilerOptions:{module:'preserve',moduleResolution:'bundler',types:[]},files:['main.ts']}));
  writeFileSync(join(root,'main.ts'),"import 'missing-project-host-package';");
  const owner=moduleGraph({sourceRoot:root});
  try{
    const snapshot=owner.describe([projectConfig(pathToFileURL(join(root,'tsconfig.json')),'compiled-program')]);
    assert.ok(snapshot.observations.some(row=>row.environment&&row.observation.path===external&&row.observation.kind==='directoryExists'));
    const hostSnapshot={...snapshot,observations:snapshot.observations.filter(row=>row.environment)};
    validateReaderSourceObservations(hostSnapshot,root);
    writeFileSync(external,'ordinary file');
    assert.throws(()=>validateReaderSourceObservations(hostSnapshot,root),/project host absence is now present/);
    assert.throws(()=>owner.describe([projectConfig(pathToFileURL(join(root,'tsconfig.json')),'compiled-program')]),/declared project external package path is present/);
  }finally{owner.close();}
});

test('declared configs retain failed probes, inherited bytes and parser enumerations as distinct facts',t=>{
  const root=testScratch(t,'project-input-facts');
  const write=(path:string,value:string)=>writeFileSync(join(root,path),value);
  mkdirSync(join(root,'src'));mkdirSync(join(root,'reference'));
  write('base.json','{"compilerOptions":{"strict":true,"module":"preserve","moduleResolution":"bundler","types":[]}}');
  write('tsconfig.json','{"extends":"./base.json","include":["src/**/*.ts"],"references":[{"path":"./reference"}]}');
  write('src/main.ts',"import './missing.js';export const value=1;");write('reference/tsconfig.json','{"compilerOptions":{"types":[]},"files":["ref.ts"]}');write('reference/ref.ts','export {};');
  const result=projectInputs([{kind:'config',path:'tsconfig.json'}],root);
  assert.deepEqual(result.configs.sort(),['base.json','reference/tsconfig.json','tsconfig.json']);
  assert.deepEqual(result.roots.sort(),['reference/ref.ts','src/main.ts']);
  assert.ok(result.observations.some(row=>row.kind==='fileExists'&&row.path===join(root,'src/missing.ts')&&row.value===false));
  assert.ok(result.observations.some(row=>row.kind==='file'&&row.path===join(root,'base.json')&&typeof row.value==='string'));
  assert.ok(result.observations.some(row=>row.kind==='entries'&&row.path===join(root,'src')));
  assert.ok(result.observations.some(row=>row.kind==='runtimeKind'&&row.path===join(root,'reference')&&row.value==='directory'));
  validateHostObservations(result.observations);
  write('src/missing.ts','export {};');
  assert.throws(()=>validateHostObservations(result.observations.filter(row=>row.kind==='fileExists'&&row.path===join(root,'src/missing.ts'))),/fileExists changed: .*src\/missing.ts/);
  assert.throws(()=>validateHostObservations(result.observations.filter(row=>row.kind==='entries'&&row.path===join(root,'src'))),/entries changed: .*src/);
  const changed=projectInputs([{kind:'config',path:'tsconfig.json'}],root);
  assert.ok(changed.modules.some(row=>row.path==='src/missing.ts'));
});

test('captured SDK stat preserves real fields and absence without granting file bytes',t=>{
  const root=testScratch(t,'project-stat-facts'),path=join(root,'value.txt'),missing=join(root,'missing.txt'),link=join(root,'link');
  writeFileSync(path,'value');
  symlinkSync(path,link);
  const fs=new OracleFilesystem();
  for(const candidate of [root,path,link,missing,join(path,'not-a-directory')]){
    let expected:ReturnType<typeof statSync>|undefined;
    try{expected=statSync(candidate);}catch(error){assert.ok(['ENOENT','ENOTDIR'].includes((error as NodeJS.ErrnoException).code??''));}
    const actual=fs.stat(candidate);
    if(!expected){assert.equal(actual,undefined);continue;}
    assert.ok(actual);assert.equal(actual.mode,expected.mode);assert.equal(actual.size,expected.size);assert.equal(actual.mtime.getTime(),expected.mtime.getTime());
  }
  const rows=fs.captured();
  assert.deepEqual(rows.map(row=>row.kind),Array(5).fill('stat'));
  assert.ok(rows.some(row=>row.path===missing&&row.value===null));
  validateHostObservations(rows);
  writeFileSync(path,'a different size');
  for(const candidate of [path,link])
    assert.throws(()=>validateHostObservations(rows.filter(row=>row.path===candidate)),/stat changed:/);
  for(const change of [()=>chmodSync(path,statSync(path).mode^0o100),()=>{
    const current=statSync(path);utimesSync(path,current.atime,new Date(current.mtime.getTime()+1000));
  }]){
    fs.clear();fs.stat(path);const previous=fs.captured();change();
    assert.throws(()=>validateHostObservations(previous),/stat changed: .*value.txt/);
  }
  const cycle=join(root,'cycle');symlinkSync(cycle,cycle);
  assert.throws(()=>fs.stat(cycle),(error:unknown)=>(error as NodeJS.ErrnoException).code==='ELOOP');
  for(const value of [{mode:2**32,size:0,mtimeMs:0},{mode:1,size:0.5,mtimeMs:0},{mode:1,size:2**53,mtimeMs:0},{mode:1,size:0,mtimeMs:8_640_000_000_000_001}])
    assert.throws(()=>validateHostObservations([{kind:'stat',path,value}]),/invalid oracle filesystem stat observation/);
});

test('captured project callbacks match the prior OS parser for symlink includes and cycles',t=>{
  const root=testScratch(t,'project-link-parity');
  mkdirSync(join(root,'src'));mkdirSync(join(root,'shared'));
  writeFileSync(join(root,'tsconfig.json'),'{"include":["src/**/*.ts"]}');
  writeFileSync(join(root,'src/main.ts'),'export {};');writeFileSync(join(root,'shared/helper.ts'),'export {};');
  symlinkSync(join(root,'src/main.ts'),join(root,'src/alias.ts'));
  symlinkSync(join(root,'shared'),join(root,'src/shared'));
  symlinkSync(join(root,'src'),join(root,'src/cycle'));
  const require=createRequire(import.meta.url),{API}=require('typescript/sync') as typeof import('typescript/sync');
  const {serverFS}=require('typescript/fs') as typeof import('typescript/fs');
  const api=new API({cwd:root,fs:{readFile:serverFS.useOS,fileExists:serverFS.useOS,directoryExists:serverFS.useOS,
    getAccessibleEntries:serverFS.useOS,realpath:serverFS.useOS,stat:serverFS.useOS,writeFile:serverFS.error,removeFile:serverFS.error}});
  let expected:string[];
  try{const parsed=api.parseConfigFile(join(root,'tsconfig.json'));assert.deepEqual(parsed.errors,[]);expected=parsed.fileNames.slice().sort();}
  finally{api.close();}
  const actual=projectInputs([{kind:'config',path:'tsconfig.json'}],root);
  assert.deepEqual(actual.roots.map(path=>join(root,path)).sort(),expected);
});

test('compiled project imports use the pinned resolver rather than literal host filenames',t=>{
  const root=testScratch(t,'project-resolved-imports');mkdirSync(join(root,'src'));mkdirSync(join(root,'outside'));
  writeFileSync(join(root,'package.json'),'{"type":"module"}');
  writeFileSync(join(root,'tsconfig.json'),'{"compilerOptions":{"module":"esnext","moduleResolution":"bundler","types":[]},"files":["src/main.ts"]}');
  writeFileSync(join(root,'src/main.ts'),"export {value} from './provider.js';\n");
  writeFileSync(join(root,'src/provider.ts'),"export {value} from '../outside/value';\n");
  writeFileSync(join(root,'outside/value.ts'),'export const value=1;');
  const actual=projectInputs([{kind:'config',path:'tsconfig.json'}],root);
  assert.deepEqual(actual.modules.find(row=>row.path==='src/main.ts')?.imports,['src/provider.ts']);
  assert.deepEqual(actual.modules.find(row=>row.path==='src/provider.ts')?.imports,['outside/value.ts']);
  assert.ok(actual.observations.some(row=>row.kind==='file'&&row.path===join(root,'outside/value.ts')));
  {
    const entry=projectConfig(pathToFileURL(join(root,'tsconfig.json')),'compiled-program');
    const graph=moduleGraph({sourceRoot:root,nodeMajor:26});
    try{
      const snapshot=graph.describe([entry]);
      assert.ok(snapshot.moduleFiles.includes('src/provider.ts'));assert.ok(snapshot.moduleFiles.includes('outside/value.ts'));
      assert.deepEqual(snapshot.hostFiles,[]);assert.ok(snapshot.observations.every(row=>row.protocol==='project'));
    }finally{graph.close();}
  }
});

test('different compiler projects retain both resolutions and host promotion in either order',t=>{
  const root=testScratch(t,'project-resolution-contexts');
  writeFileSync(join(root,'package.json'),'{"type":"module"}');writeFileSync(join(root,'main.ts'),"export {value} from '@value';");
  for(const name of ['first','second']){
    writeFileSync(join(root,name+'.ts'),'export const value=1;');
    writeFileSync(join(root,name+'.json'),JSON.stringify({compilerOptions:{module:'esnext',moduleResolution:'bundler',types:[],paths:{'@value':['./'+name+'.ts']}},files:['main.ts']}));
  }
  const first=projectConfig(pathToFileURL(join(root,'first.json')),'compiled-program'),second=projectConfig(pathToFileURL(join(root,'second.json')),'compiled-program');
  for(const entries of [[first,second,'main.ts'],['main.ts',second,first],[second,first]]){
    const graph=moduleGraph({sourceRoot:root,nodeMajor:26});
    try{
      const snapshot=graph.describe(entries);
      assert.ok(snapshot.moduleFiles.includes('first.ts'));assert.ok(snapshot.moduleFiles.includes('second.ts'));
      assert.deepEqual(snapshot.hostFiles,entries.includes('main.ts')?['main.ts']:[]);
      assert.ok(snapshot.observations.some(row=>row.observation.kind==='file'&&row.observation.path===join(root,'first.ts')));
      assert.ok(snapshot.observations.some(row=>row.observation.kind==='file'&&row.observation.path===join(root,'second.ts')));
    }finally{graph.close();}
  }
});


test('the pinned Program retains per-usage NodeNext conditions and explicit type modes',t=>{
  const root=testScratch(t,'project-usage-modes');
  const write=(path:string,text:string)=>writeFileSync(join(root,path),text);
  write('package.json',JSON.stringify({name:'dual',type:'module',exports:{'.':{import:'./import.mts',require:'./require.cts'}}}));
  write('import.mts','export const value=1;export type Kind="import";');
  write('require.cts','export const value=2;export type Kind="require";');
  write('mixed.mts',"import {value} from 'dual';import required = require('dual');export const pair=[value,required.value];");
  write('type-require.mts',`import type {Kind} from 'dual' with {'resolution-mode':'require'};export type Value=Kind;`);
  write('type-import.cts',`import type {Kind} from 'dual' with {'resolution-mode':'import'};export type Value=Kind;`);
  write('tsconfig.json',JSON.stringify({compilerOptions:{module:'nodenext',moduleResolution:'nodenext',types:[]},files:['mixed.mts','type-require.mts','type-import.cts']}));
  const result=projectInputs([{kind:'config',path:'tsconfig.json'}],root),edges=new Map(result.modules.map(row=>[row.path,row.imports]));
  assert.deepEqual(edges.get('mixed.mts')?.slice().sort(),['import.mts','require.cts']);
  assert.deepEqual(edges.get('type-require.mts'),['require.cts']);
  assert.deepEqual(edges.get('type-import.cts'),['import.mts']);
  assert.ok(result.installedObservations.some(row=>row.observation.kind==='file'&&row.capability.kind==='typescript-sdk'));
  assert.ok(result.modules.every(row=>!row.path.includes('node_modules')));
  const destination=testScratch(t,'project-usage-copy');
  const staged=copyModuleClosure([projectConfig(pathToFileURL(join(root,'tsconfig.json')),'compiled-program')],destination,{sourceRoot:root});
  assert.ok(staged.includes('import.mts'));assert.ok(staged.includes('require.cts'));
  assert.ok(staged.every(path=>!path.includes('node_modules')));
});

test('allowJs uses each actual package goal for import and require conditions',t=>{
  const root=testScratch(t,'project-allowjs-goals');
  for(const goal of ['module','commonjs']){
    mkdirSync(join(root,goal));
    const write=(name:string,text:string)=>writeFileSync(join(root,goal,name),text);
    write('package.json',JSON.stringify({name:'dual',type:goal,exports:{'.':{import:'./import.mts',require:'./require.cts'}}}));
    write('import.mts','export const value=1;');write('require.cts','export const value=2;');
    write('entry.js',goal==='module'?"import {value} from 'dual';export {value};":"const value=require('dual');module.exports=value;");
  }
  writeFileSync(join(root,'tsconfig.json'),JSON.stringify({compilerOptions:{module:'nodenext',moduleResolution:'nodenext',allowJs:true,types:[]},files:['module/entry.js','commonjs/entry.js']}));
  const result=projectInputs([{kind:'config',path:'tsconfig.json'}],root),edges=new Map(result.modules.map(row=>[row.path,row.imports]));
  assert.deepEqual(edges.get('module/entry.js'),['module/import.mts']);
  assert.deepEqual(edges.get('commonjs/entry.js'),['commonjs/require.cts']);
});


test('installed SDK facts retain exact authenticated membership and no repository byte role',t=>{
  const root=testScratch(t,'project-installed-facts');
  writeFileSync(join(root,'package.json'),'{"type":"module"}');
  writeFileSync(join(root,'entry.ts'),'export {};');writeFileSync(join(root,'tsconfig.json'),'{"files":["entry.ts"],"compilerOptions":{"types":[]}}');
  const graph=moduleGraph({sourceRoot:root});
  try{
    const snapshot=graph.describe([projectConfig(pathToFileURL(join(root,'tsconfig.json')),'compiled-program')]),row=snapshot.observations.find(row=>row.capability&&row.observation.kind==='file');
    assert.ok(row?.capability);assert.equal(readerObservationDependency(root,row),undefined);
    assert.ok(!snapshot.ownedFiles.some(path=>path.includes('node_modules')));
    validateReaderSourceObservations(snapshot,root);
    const changed=structuredClone(snapshot),mutation=changed.observations.find(item=>item.capability)!;
    assert.ok(mutation.capability?.kind==='typescript-sdk');mutation.capability.identity.rootPackageSha256='0'.repeat(64);
    assert.throws(()=>validateReaderSourceObservations(changed,root),/not an authenticated installed SDK fact/);
    const unlisted=structuredClone(snapshot),outside=unlisted.observations.find(item=>item.capability&&item.observation.kind==='file')!;
    outside.observation.path=join(root,'entry.ts');
    assert.throws(()=>validateReaderSourceObservations(unlisted,root),/not an authenticated installed SDK fact/);
  }finally{graph.close();}
});

test('equal capability answers retain distinct authorities and validate each descriptor',t=>{
  const root=testScratch(t,'project-capability-authorities');
  writeFileSync(join(root,'package.json'),'{"type":"module"}');
  writeFileSync(join(root,'entry.ts'),'export {};');writeFileSync(join(root,'tsconfig.json'),'{"files":["entry.ts"],"compilerOptions":{"types":[]}}');
  const graph=moduleGraph({sourceRoot:root});
  try{
    const snapshot=graph.describe([projectConfig(pathToFileURL(join(root,'tsconfig.json')),'compiled-program')]);
    const row=snapshot.observations.find(row=>row.capability?.kind==='typescript-sdk'&&row.observation.kind==='file')!;
    assert.ok(row.capability?.kind==='typescript-sdk');
    const invalid=structuredClone(row.capability);invalid.identity.rootPackageSha256='0'.repeat(64);
    const capture=projectObservationCapture(root),fact={observation:row.observation,capability:row.capability,causes:row.causes};
    capture.retain(fact);capture.retain(structuredClone(fact));
    capture.retain({...fact,capability:invalid});
    const other=snapshot.observations.find(other=>other.capability?.kind==='typescript-sdk'&&other.observation.path!==row.observation.path)!;
    assert.ok(other);capture.retain({observation:other.observation,capability:other.capability,causes:other.causes});
    assert.throws(()=>capture.retain({...fact,observation:{...row.observation,value:'0'.repeat(64)}}),/project observation changed/);
    const facts=capture.finish();assert.equal(facts.length,3,'equal answers coalesce only with identical authority');
    const observations=facts.map(fact=>({...fact,reader:row.reader,context:row.context,protocol:row.protocol}));
    const valid=observations.filter(row=>row.capability?.kind==='typescript-sdk'&&row.capability.identity.rootPackageSha256!==invalid.identity.rootPackageSha256);
    assert.equal(valid.length,2);assert.equal(valid[0]!.capability,valid[1]!.capability,'one detached descriptor serves its own facts');
    validateReaderBatchObservations([{...snapshot,observations:valid}],root);
    const different=observations.filter(row=>!valid.includes(row));
    for(const observations of [[...valid,...different],[...different,...valid]]){
      assert.throws(()=>validateReaderBatchObservations([{...snapshot,observations}],root),/not an authenticated installed SDK fact/);
      assert.throws(()=>validateReaderSourceObservations({...snapshot,observations},root),/not an authenticated installed SDK fact/);
    }
  }finally{graph.close();}
});


test('a project package search outside its source retains facts and refuses implicit fixture authority',t=>{
  const root=testScratch(t,'project-unbounded-package-search'),destination=testScratch(t,'project-unbounded-package-destination');
  writeFileSync(join(root,'entry.ts'),'export {};');writeFileSync(join(root,'tsconfig.json'),'{"files":["entry.ts"]}');
  const result=projectInputs([{kind:'config',path:'tsconfig.json'}],root);
  assert.ok(result.observations.some(row=>row.kind==='fileExists'&&!row.path.startsWith(root+'/')));
  assert.throws(()=>copyModuleClosure([projectConfig(pathToFileURL(join(root,'tsconfig.json')),'compiled-program')],destination,{sourceRoot:root}),/needs an external capability/);
});


test('one project API keeps fresh transactions after changed inputs and failures until explicit close',t=>{
  const root=testScratch(t,'project-api-lifetime');
  const write=(name:string,text:string)=>writeFileSync(join(root,name),text);
  write('package.json',JSON.stringify({name:'dual',type:'module',exports:{'.':'./first.ts'}}));
  write('first.ts','export const value=1;');write('second.ts','export const value=2;');
  write('entry.ts',"import {value} from 'dual';export {value};");
  write('tsconfig.json',JSON.stringify({compilerOptions:{module:'nodenext',moduleResolution:'nodenext',types:[]},include:['*.ts']}));
  const require=createRequire(import.meta.url);let captures=0,fail=false;
  const capture=captureToolchain(join(require.resolve('typescript/package.json'),'..'));
  const owner=projectInputOwner(root,()=>{captures++;if(fail)throw Error('supplied toolchain acquisition failure');return capture;});
  assert.equal(captures,0,'the SDK API/capability is lazy');
  try{
    const first=owner.read([{kind:'config',path:'tsconfig.json'}]);
    assert.deepEqual(first.modules.find(row=>row.path==='entry.ts')?.imports,['first.ts']);
    write('package.json',JSON.stringify({name:'dual',type:'module',exports:{'.':'./second.ts'}}));
    write('added.ts','export const added=1;');
    const second=owner.read([{kind:'config',path:'tsconfig.json'}]);
    assert.deepEqual(second.modules.find(row=>row.path==='entry.ts')?.imports,['second.ts']);assert.ok(second.roots.includes('added.ts'));
    assert.ok(!first.roots.includes('added.ts'),'reported primitives remain detached from later transactions');
    for(const value of [first,second])assert.ok(value.installedObservations.some(row=>row.observation.kind==='file'&&row.observation.value!==null),'each fresh Program supplies actual SDK byte observations');
    write('tsconfig.json','{invalid');assert.throws(()=>owner.read([{kind:'config',path:'tsconfig.json'}]),/compiled input cannot be parsed/);
    write('tsconfig.json','{"compilerOptions":{"types":[]},"files":["entry.ts"]}');
    fail=true;assert.throws(()=>owner.read([{kind:'config',path:'tsconfig.json'}]),/supplied toolchain acquisition failure/);
    fail=false;assert.ok(owner.read([{kind:'config',path:'tsconfig.json'}]).roots.includes('entry.ts'),'a failed Program transaction disposes before a new read');
    const changedCapture={...capture,nativeFiles:new Map(capture.nativeFiles)};
    const library=second.installedObservations.find(row=>row.observation.kind==='file'&&row.observation.path.endsWith('/lib.es5.d.ts')&&capture.nativeFiles.has(relative(capture.nativeRoot,row.observation.path)));
    assert.ok(library);changedCapture.nativeFiles.set(relative(capture.nativeRoot,library.observation.path),Buffer.from('changed SDK bytes'));
    const invalid=projectInputOwner(root,()=>changedCapture);
    try{assert.throws(()=>invalid.read([{kind:'config',path:'tsconfig.json'}]),/project input escapes source root/);}finally{invalid.close();}
  }finally{owner.close();}
  owner.close();assert.throws(()=>owner.read([]),/project input owner is closed/);
  const unopened=projectInputOwner(root,()=>{throw Error('closed lazy owner acquired SDK');});unopened.close();assert.throws(()=>unopened.read([]),/closed/);
});

test('a closed canonical graph refuses traversal and closes its lazy project owner',t=>{
  const root=testScratch(t,'closed-project-graph');writeFileSync(join(root,'entry.ts'),'export {};');
  writeFileSync(join(root,'tsconfig.json'),' {"compilerOptions":{"types":[]},"files":["entry.ts"]}');writeFileSync(join(root,'package.json'),'{}');
  const graph=moduleGraph({sourceRoot:root});graph.describe([projectConfig(pathToFileURL(join(root,'tsconfig.json')),'compiled-program')]);graph.close();graph.close();
  assert.throws(()=>graph.describe(['entry.ts']),/module graph is closed/);assert.throws(()=>graph.membershipIndex(),/module graph is closed/);
});


test('graph closure attempts both acquired APIs and retains both named failures',()=>{
  const closed:string[]=[],project=Error('supplied project close failure'),parser=Error('supplied parser close failure');
  assert.throws(()=>closeModuleGraphOwners([
    {name:'project API',close(){closed.push('project');throw project;}},
    undefined,
    {name:'parser API',close(){closed.push('parser');throw parser;}},
  ]),(error:unknown)=>{
    assert.ok(error instanceof AggregateError);assert.deepEqual(error.errors.map(item=>item.cause),[project,parser]);
    assert.match(error.errors[0].message,/project API/);assert.match(error.errors[1].message,/parser API/);return true;
  });
  assert.deepEqual(closed,['project','parser']);assert.doesNotThrow(()=>closeModuleGraphOwners([undefined,undefined]));
});


test('project roles retain Program reads and add runtime assets only for compiled programs in either order',t=>{
  const root=testScratch(t,'project-role-assets');
  mkdirSync(join(root,'tooling/gate/reader-inputs'),{recursive:true});
  writeFileSync(join(root,'tooling/gate/reader-inputs/main.ts'),'export const dataDirectory=(url:URL)=>url;');
  writeFileSync(join(root,'tsconfig.json'),JSON.stringify({compilerOptions:{module:'esnext',moduleResolution:'bundler',types:[]},files:['main.ts']}));
  writeFileSync(join(root,'main.ts'),"import {dataDirectory} from './tooling/gate/reader-inputs/main.ts';export const asset=new URL('./generated.bin',import.meta.url);dataDirectory(new URL('./runtime-data/',import.meta.url));");
  const typecheck=projectConfig(pathToFileURL(join(root,'tsconfig.json')),'type-check');
  const executable=projectConfig(pathToFileURL(join(root,'tsconfig.json')),'compiled-program');
  const graph=moduleGraph({sourceRoot:root});
  try{
    const checked=graph.describe([typecheck]);
    assert.ok(checked.files.includes('main.ts'));assert.ok(checked.files.includes('tooling/gate/reader-inputs/main.ts'));
    assert.ok(!checked.files.includes('generated.bin'));
    assert.ok(!checked.directories.some(row=>row.directory==='runtime-data'));
    assert.ok(!checked.observations.some(row=>row.observation.path===join(root,'generated.bin')));
    for(const entries of [[executable],[typecheck,executable],[executable,typecheck]])
      assert.throws(()=>graph.describe(entries),/ENOENT.*generated.bin/);
    writeFileSync(join(root,'generated.bin'),'runtime bytes');
    assert.throws(()=>graph.describe([executable]),/ENOENT.*runtime-data/);
    mkdirSync(join(root,'runtime-data'));writeFileSync(join(root,'runtime-data/value.txt'),'runtime data');
    // dataDirectory populations are tracked: the private repository supplies
    // that population through its own independent Git inventory.
    for(const args of [['init','-q'],['add','.']])execFileSync('git',gitArguments(args),{cwd:root,env:fixtureEnvironment(t)});
    for(const entries of [[typecheck,executable],[executable,typecheck]]){
      const both=graph.describe(entries);
      assert.ok(both.files.includes('generated.bin'));assert.ok(both.files.includes('runtime-data/value.txt'));
    }
  }finally{graph.close();}
});
