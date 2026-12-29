import assert from 'node:assert/strict';
import {existsSync,mkdirSync,readFileSync,readdirSync,writeFileSync} from 'node:fs';
import {dirname,join} from 'node:path';
import {fileURLToPath,pathToFileURL} from 'node:url';
import {test} from 'node:test';
import {installationInputs,dependencySourceInputs,installationStatusInputs} from './reader-inputs/main.ts';
import {moduleGraph,type InputSnapshot} from './module-closure.ts';
import {copyModuleClosure} from './module-closure-fixture.ts';
import {testScratch} from './test-scratch.ts';
import {spawnTest} from './test-wait.ts';
import {gitArguments} from './git-arguments/main.ts';
import {withPackageManager} from '../inputs/package-manager.ts';
import {installDependencies,installationCatalogTrust} from '../inputs/dependency-inputs.ts';
import {oracleWorkspaceEnvironment,privateDependencyCache} from '../differential/oracle-workspace-fixture.ts';
import {readDependencyCatalog} from '../inputs/dependency-catalog.ts';
import {oracleWorkspaceFixture} from '../differential/oracle-workspace-fixture.ts';
import {dependencySourceCandidates} from '../inputs/dependency-source-candidates.ts';
import {installationSelectionPath,installationStatusCandidates,gitStatusInputPopulation} from '../inputs/dependency-input-names.ts';

/** Every present file a snapshot read or observed, a race guard's own observations included. */
const read=(snapshot:InputSnapshot)=>[...new Set([...snapshot.files,...snapshot.optionalFiles.flatMap(row=>row.present?[row.path]:[])])].sort();

test('Git fence descriptors follow their indexed owners and retain control-file absences',t=>{
  const root=testScratch(t,'git-fence-populations');
  const put=(path:string,text:string)=>{mkdirSync(dirname(join(root,path)),{recursive:true});writeFileSync(join(root,path),text);};
  const git=(...args:string[])=>{const result=spawnTest('git',gitArguments(args),{cwd:root,encoding:'utf8'});assert.equal(result.status,0,result.stderr);};
  put('tooling/first.ts','export const value=1;');put('tests/programs/not-tooling.ts','corpus');
  put('.gitattributes','*.ts text\n');put('package.json','{"private":true}');
  put('packages/one/package.json','{"name":"one","bin":"./command.js"}');put('packages/one/command.js','#!/usr/bin/env node\n');put('packages/one/value.txt','workspace bytes');
  put('packages/one/.gitignore','ignored\n');git('init','-q');git('add','.');
  const describe=(kind:'producer'|'installation')=>{
    const graph=moduleGraph({sourceRoot:root});
    try{return graph.describe([kind==='producer'?dependencySourceInputs(pathToFileURL(root+'/')):installationStatusInputs(pathToFileURL(root+'/'))]);}
    finally{graph.close();}
  };
  const producer=describe('producer');
  assert.deepEqual(read(producer).filter(path=>path.endsWith('.ts')),dependencySourceCandidates(root));
  assert.ok(read(producer).includes('.gitattributes'));assert.ok(!producer.files.includes('tests/programs/not-tooling.ts'));
  assert.ok(producer.optionalFiles.some(row=>row.path==='tooling/.gitignore'&&!row.present));
  assert.ok(!producer.placingFiles.includes('tooling/first.ts'),'a Git content read never places that module for execution');
  const installed=describe('installation');
  for(const path of ['packages/one/package.json','packages/one/command.js','packages/one/.gitignore'])assert.ok(read(installed).includes(path),path);
  assert.ok(!installed.files.includes('packages/one/value.txt'),'workspace code is a consumer input, not an installation input');
  assert.ok(installed.optionalFiles.some(row=>row.path==='packages/one/.npmrc'&&!row.present),'an importer retains its absent installation configuration');
  assert.ok(!installed.directories.some(row=>row.directory==='packages/one'&&row.kind==='inspection'));
  put('tooling/next.ts','export const value=2;');put('packages/two/package.json','{"name":"two"}');git('add','.');
  assert.ok(read(describe('producer')).includes('tooling/next.ts'));
  assert.ok(read(describe('installation')).includes('packages/two/package.json'));
  const names=['package.json','packages/one/package.json','packages/two/package.json'];
  assert.ok(names.filter(installationSelectionPath).every(path=>installationStatusCandidates(names,path=>readFileSync(join(root,path),'utf8')).includes(path)));
  const literal=gitStatusInputPopulation(['space/glob[1]*?.ts'],['space/glob[1]*?.ts','space/glob1ZZ.ts']);
  assert.deepEqual(literal.files,['space/glob[1]*?.ts']);assert.ok(literal.controls.includes('space/.gitattributes'));
});

test('oracle workspace staging separates verified installer pins from explicit status candidates',t=>{
  const source=fileURLToPath(new URL('../..',import.meta.url)),tree=testScratch(t,'oracle-workspace-pins');
  const git=(root:string,...args:string[])=>{
    const result=spawnTest('git',gitArguments(args),{cwd:root,encoding:'utf8',maxBuffer:Infinity});assert.equal(result.status,0,result.stderr+String(result.error??''));return result.stdout;
  };
  const shared=dirname(git(source,'rev-parse','--path-format=absolute','--git-common-dir').trim());
  const catalog=readDependencyCatalog(installationCatalogTrust(shared,source),source);assert.equal(catalog.state,'current');
  const pins=new Set(catalog.catalog.identity.inputs.filter(row=>row.sha256!=='absent').map(row=>row.path));
  const outside=git(source,'ls-files','-z','--',':(glob)**/package.json').split('\0').find(path=>path&&!pins.has(path));assert.ok(outside);
  assert.throws(()=>oracleWorkspaceFixture(t,tree,{source,mode:'staging',coldInstall:true}),/cold installer requires a private dependency cache/);
  const {metadata}=oracleWorkspaceFixture(t,tree,{source,mode:'staging'});
  for(const path of pins)assert.deepEqual(readFileSync(join(tree,path)),readFileSync(join(source,path)),path);
  assert.ok(metadata.includes(outside),'the explicit installation-status population reproduces non-importer candidates');
  assert.deepEqual(readFileSync(join(tree,outside)),readFileSync(join(source,outside)));
  const staged=git(tree,'ls-files','-z','--',':(glob)**/package.json').split('\0').filter(Boolean);
  const tracked=git(source,'ls-files','-z').split('\0').filter(Boolean);
  const candidates=new Set(installationStatusCandidates(tracked,path=>readFileSync(join(source,path),'utf8')));
  assert.ok(staged.every(path=>pins.has(path)||candidates.has(path)),'each staged manifest belongs to the pin or status population');
  assert.ok(!pins.has(outside),'a status candidate is not silently promoted to an image identity input');
});

test('verified installation pins acquire a new workspace manifest without a declaration edit',async t=>{
  const parent=testScratch(t,'installation-population'),shared=join(parent,'shared'),root=join(parent,'source');
  mkdirSync(join(shared,'.git'),{recursive:true});mkdirSync(root);
  const env=oracleWorkspaceEnvironment(t,privateDependencyCache(t,shared));
  const put=(path:string,value:string)=>{mkdirSync(dirname(join(root,path)),{recursive:true});writeFileSync(join(root,path),value);};
  const git=(...args:string[])=>{const result=spawnTest('git',gitArguments(args),{cwd:root,encoding:'utf8'});assert.equal(result.status,0,result.stderr);};
  put('package.json',JSON.stringify({name:'owned-pins',private:true,packageManager:'pnpm@10.15.0'}));
  put('pnpm-workspace.yaml',"packages:\n  - 'packages/*'\n");put('.gitignore','node_modules/\n');
  put('packages/first/package.json',JSON.stringify({name:'first-owned-pin',version:'1.0.0'}));
  put('tooling/gate/reader-inputs/main.ts','export const installationInputs=url=>({url});');
  put('tooling/private/pins.ts',"import {installationInputs} from '../gate/reader-inputs/main.ts';installationInputs(new URL('../..',import.meta.url));");
  put('docs/ordinary.md','prose');
  git('init','-q');git('add','.');
  const refresh=async()=>{
    await withPackageManager(root,{},manager=>manager.run(['install','--offline','--lockfile-only','--ignore-scripts']));
    git('add','.');await installDependencies(shared,root,{env});
    const trust=installationCatalogTrust(shared,root,env);assert.ok(trust);return trust;
  };
  const entry=installationInputs(pathToFileURL(root+'/'));
  const describe=(trust:ReturnType<typeof installationCatalogTrust>)=>{
    const graph=moduleGraph({sourceRoot:root,dependencyCatalog:trust,unavailableInputs:'refuse'});try{return graph.describe([entry]);}finally{graph.close();}
  };
  const original=await refresh(),before=describe(original);
  assert.ok(read(before).includes('packages/first/package.json'));
  assert.ok(before.files.includes('tooling/gate/reader-inputs/main.ts'),'the target recipe is a selection input alongside installation metadata');
  assert.throws(()=>describe(null),/installation input population is unavailable: installation catalog is missing/);
  put('packages/second/package.json',JSON.stringify({name:'second-owned-pin',version:'1.0.0'}));
  const current=await refresh(),after=describe(current);
  assert.ok(read(after).includes('packages/second/package.json'));
  assert.throws(()=>describe(original),/catalog digest mismatch|installation input population is unavailable: .*pin changed/);
  const destination=join(parent,'copy');mkdirSync(destination);
  assert.throws(()=>copyModuleClosure([entry],destination,{sourceRoot:root,dependencyCatalog:null}),/fixture closure.*installation input population is unavailable/);
  copyModuleClosure([entry],destination,{sourceRoot:root,dependencyCatalog:current});
  assert.equal(readFileSync(join(destination,'packages/second/package.json'),'utf8'),readFileSync(join(root,'packages/second/package.json'),'utf8'));
  put('pnpm-lock.yaml',readFileSync(join(root,'pnpm-lock.yaml'),'utf8')+'\n# changed pin\n');
  assert.throws(()=>describe(current),/installation input population is unavailable: .*pin changed: pnpm-lock.yaml/);
});

test('population and host leaves do not inherit the execution fences',()=>{
  const root=fileURLToPath(new URL('../..',import.meta.url)),graph=moduleGraph({sourceRoot:root});
  try{
    for(const entry of ['tooling/inputs/dependency-source-candidates.ts','tooling/gate/host-environment.ts','tooling/inputs/dependency-catalog.ts','tooling/gate/module-closure.ts']){
      const snapshot=graph.describe([entry]);
      assert.ok(!snapshot.files.includes('tooling/tasks/new.ts'),entry+' owns no tooling-wide status reads');
      assert.ok(!snapshot.moduleFiles.includes('tooling/inputs/dependency-source-state.ts'),entry+' never executes the source fence');
      assert.ok(!snapshot.moduleFiles.includes('tooling/differential/oracle-dependencies.ts'),entry+' never prepares a dependency image');
    }
    const fence=graph.describe(['tooling/inputs/dependency-source-state.ts']);
    assert.ok(read(fence).includes('tooling/tasks/new.ts'),'the executable fence keeps its observed population');
    assert.ok(!fence.files.includes('tooling/tasks/new.ts'),'a non-member race-guard observation does not select preparation');
  }finally{graph.close();}
});

test('fixture staging separates fence inspection from reproductive facts with order-independent promotion',t=>{
  const root=testScratch(t,'staging-roles'),put=(name:string,body:string)=>{mkdirSync(dirname(join(root,name)),{recursive:true});writeFileSync(join(root,name),body);};
  put('tooling/gate/reader-inputs/main.ts','export const dependencySourceInputs=(url:URL)=>({url});');
  put('tooling/fence.ts',"import {dependencySourceInputs} from './gate/reader-inputs/main.ts';export const input=dependencySourceInputs(new URL('../',import.meta.url));");
  put('tooling/unrelated.ts','export const value=1;');put('.gitignore','ignored\n');
  const git=(...args:string[])=>{const result=spawnTest('git',gitArguments(args),{cwd:root,encoding:'utf8'});assert.equal(result.status,0,result.stderr);};git('init','-q');git('add','.');
  const describe=(entries:Parameters<ReturnType<typeof moduleGraph>['describe']>[0])=>{const graph=moduleGraph({sourceRoot:root});try{return graph.describe(entries);}finally{graph.close();}};
  const selected=describe(['tooling/fence.ts']);
  assert.ok(read(selected).includes('tooling/unrelated.ts'));assert.ok(!selected.files.includes('tooling/unrelated.ts'));assert.ok(!selected.placingFiles.includes('tooling/unrelated.ts'));assert.ok(!selected.stagingFiles.includes('tooling/unrelated.ts'));
  assert.ok(selected.optionalFiles.some(row=>row.path==='.gitignore'&&row.inspectionOnly));
  const destination=testScratch(t,'stage-fence');copyModuleClosure(['tooling/fence.ts'],destination,{sourceRoot:root});
  assert.equal(existsSync(join(destination,'tooling/unrelated.ts')),false);assert.equal(existsSync(join(destination,'.gitignore')),false);
  for(const entries of [['tooling/fence.ts','tooling/unrelated.ts'],['tooling/unrelated.ts','tooling/fence.ts']]){
    const promotedSnapshot=describe(entries);
    assert.ok(promotedSnapshot.files.includes('tooling/unrelated.ts'));assert.ok(promotedSnapshot.stagingFiles.includes('tooling/unrelated.ts'));
    const promoted=testScratch(t,'stage-promotion');copyModuleClosure(entries,promoted,{sourceRoot:root});assert.equal(readFileSync(join(promoted,'tooling/unrelated.ts'),'utf8'),'export const value=1;');
  }
  const direct=dependencySourceInputs(pathToFileURL(root+'/')),explicit=testScratch(t,'stage-explicit');
  assert.ok(describe([direct]).stagingFiles.includes('tooling/unrelated.ts'));copyModuleClosure([direct],explicit,{sourceRoot:root});
  assert.equal(readFileSync(join(explicit,'.gitignore'),'utf8'),'ignored\n');assert.ok(existsSync(join(explicit,'tooling/unrelated.ts')));
});

test('data reproduction cannot revive an inspection-only immutable owner inside a private population',t=>{
  const root=testScratch(t,'inspection-data-owner'),put=(path:string,text:string)=>{mkdirSync(dirname(join(root,path)),{recursive:true});writeFileSync(join(root,path),text);};
  put('tooling/gate/reader-inputs/main.ts','export const installationStatusInputs=url=>({url});export const dataDirectory=url=>url;export const fileInput=url=>url;');
  put('tooling/reader.ts',"import {installationStatusInputs,dataDirectory} from './gate/reader-inputs/main.ts';installationStatusInputs(new URL('../',import.meta.url));dataDirectory(new URL('../packages/',import.meta.url));");
  put('tooling/immutable.ts',"import {fileInput} from './gate/reader-inputs/main.ts';fileInput(new URL('../packages/one/package.json',import.meta.url));");
  put('packages/one/package.json','{"name":"private-metadata-control"}');
  const git=(...args:string[])=>{const result=spawnTest('git',gitArguments(args),{cwd:root,encoding:'utf8'});assert.equal(result.status,0,result.stderr);};git('init','-q');git('add','.');
  const describe=(entries:string[])=>{const graph=moduleGraph({sourceRoot:root});try{return graph.describe(entries);}finally{graph.close();}};
  const inspected=describe(['tooling/reader.ts']),path='packages/one/package.json';
  assert.ok(inspected.files.includes(path));assert.ok(read(inspected).includes(path));assert.ok(inspected.stagingFiles.includes(path));
  assert.ok(!inspected.ownedFiles.includes(path),'only the data population reproduces this inspection fact');
  assert.ok(inspected.optionalFiles.some(row=>row.path===path&&row.inspectionOnly),'source validation retains the full inspection fact');
  const destination=testScratch(t,'inspection-private-copy');mkdirSync(join(destination,'packages'));
  copyModuleClosure(['tooling/reader.ts'],destination,{sourceRoot:root,dataNamespaces:{packages:'owned empty package population'}});
  assert.equal(existsSync(join(destination,path)),false,'private data substitution keeps the population empty');
  assert.deepEqual(readdirSync(join(destination,'packages')),[]);
  for(const entries of [['tooling/reader.ts','tooling/immutable.ts'],['tooling/immutable.ts','tooling/reader.ts']]){
    assert.ok(describe(entries).ownedFiles.includes(path),'an actual immutable visit promotes ownership in either order');
    const promoted=testScratch(t,'inspection-immutable-copy');mkdirSync(join(promoted,'packages'));copyModuleClosure(entries,promoted,{sourceRoot:root,dataNamespaces:{packages:'owned empty package population'}});
    assert.equal(readFileSync(join(promoted,path),'utf8'),'{"name":"private-metadata-control"}');
  }
});
