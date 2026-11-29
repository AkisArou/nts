import {gitArguments} from "../gate/git-arguments/main.ts";
import assert from "node:assert/strict";
import {existsSync,mkdirSync,readdirSync,readFileSync,realpathSync,rmSync,writeFileSync} from "node:fs";
import {readFile} from "node:fs/promises";
import {createHash} from "node:crypto";
import {basename,dirname,join} from "node:path";
import {test} from "node:test";
import {spawnTest,waitFor} from "../gate/test-wait.ts";
import {DEPENDENCY_LOCK_STRIPES,DEPENDENCY_RECEIPT_WRITER,dependencyLockPath,identity,installDependencies,installRunImage,installationCatalogState,installationCatalogPath,installationCatalogTrust,installationIdentityPath,lockedDependency} from "./dependency-inputs.ts";
import {oracleWorkspaceEnvironment,privateDependencyCache} from '../differential/oracle-workspace-fixture.ts';
import {installedCatalogFixture} from '../gate/installed-catalog-fixture.ts';
import {readDependencyCatalog} from './dependency-catalog.ts';
import {withPackageManager} from "./package-manager.ts";
import {registerHooks} from 'node:module';
import {fileURLToPath,pathToFileURL} from 'node:url';
import {copyModuleClosure} from '../gate/module-closure-fixture.ts';
import {testScratch} from '../gate/test-scratch.ts';
import {assignTestValues,fixtureEnvironment} from '../gate/test-environment.ts';
import {FIXTURE_DEPENDENCY_CACHE,FIXTURE_ENVIRONMENT} from '../gate/cache-capabilities.ts';
import {ENVIRONMENT_CONTEXT} from '../differential/oracle-seal/main.ts';

test('only an owned test environment requires a private cache for dependency writes',t=>{
  const scratch=testScratch(t,'dependency-write-authority'),main=join(scratch,'main'),account=join(scratch,'account');
  mkdirSync(main);
  const env=fixtureEnvironment(t);
  for(const args of [['init','-q','-b','main'],['commit','-qm','empty main','--allow-empty']]){
    const result=spawnTest('git',gitArguments(args),{cwd:main,env,encoding:'utf8'});
    assert.equal(result.status,0,result.stderr);
  }
  const grantRoot=join(scratch,'grant');
  mkdirSync(join(grantRoot,'.git'),{recursive:true});
  const ungranted=oracleWorkspaceEnvironment(t,privateDependencyCache(t,grantRoot),env);
  assignTestValues(ungranted,{[FIXTURE_DEPENDENCY_CACHE]:undefined});
  // Use a private account observation so a regressed guard cannot write to
  // the actual shared cache. The no-package archive exercises the real writer.
  const code=`
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {existsSync,realpathSync} from 'node:fs';
import {registerHooks} from 'node:module';
import {join} from 'node:path';
import {durableRecord} from ${JSON.stringify(new URL('../gate/durable-record.ts',import.meta.url).href)};
const [mode,main,account]=process.argv.slice(1);
const subject=${JSON.stringify(new URL('./dependency-inputs.ts',import.meta.url).href)};
const hooks=registerHooks({resolve(specifier,context,next){
  if(specifier==='node:os'&&context.parentURL===subject)
    return {url:'data:text/javascript,'+encodeURIComponent('export const userInfo=()=>({homedir:'+JSON.stringify(account)+'})'),shortCircuit:true};
  return next(specifier,context);
}});
const {acquireRevision,dependencyCache,installationCatalogPath,installationIdentityPath}=await import(subject);
hooks.deregister();
const namespace=join(account,'.cache','nts-dependencies',createHash('sha256').update(realpathSync(main)).digest('hex'));
if(mode==='owned'){
  await assert.rejects(acquireRevision(main,main,'HEAD'),/NTS_FIXTURE_DEPENDENCY_CACHE is missing/);
  await assert.rejects(acquireRevision(main,main,'HEAD',{}),/NTS_FIXTURE_DEPENDENCY_CACHE is missing/);
  assert.throws(()=>durableRecord(installationCatalogPath(main,main),{fixture:'source catalog handoff'}),/NTS_FIXTURE_DEPENDENCY_CACHE is missing/);
  assert.throws(()=>installationCatalogPath(main,main,{}),/NTS_FIXTURE_DEPENDENCY_CACHE is missing/);
  assert.throws(()=>installationIdentityPath(main,main),/NTS_FIXTURE_DEPENDENCY_CACHE is missing/);
  assert.throws(()=>dependencyCache(main,{}),/NTS_FIXTURE_DEPENDENCY_CACHE is missing/);
  assert.equal(existsSync(namespace),false);
}else{
  assert.throws(()=>dependencyCache(main,{NTS_FIXTURE_DEPENDENCY_CACHE:main}),/NTS_FIXTURE_DEPENDENCY_CACHE requires an owned fixture environment/);
  await acquireRevision(main,main,'HEAD');
  assert.equal(existsSync(join(namespace,'acquiring')),true);
  durableRecord(installationCatalogPath(main,main),{fixture:'source catalog handoff'});
  assert.equal(existsSync(join(namespace,'trees',createHash('sha256').update(realpathSync(main)).digest('hex')+'.catalog.json')),true);
}
`;
  const production={...ungranted};
  delete production[ENVIRONMENT_CONTEXT];
  delete production[FIXTURE_ENVIRONMENT];
  for(const [mode,childEnv] of [['owned',ungranted],['production',production],['shell-marker',{...production,[FIXTURE_ENVIRONMENT]:'1'}]] as const){
    const result=spawnTest(process.execPath,['--input-type=module','-e',code,mode,main,account],{cwd:main,env:childEnv,encoding:'utf8'});
    assert.equal(result.status,0,result.stdout+result.stderr);
  }
});

test('the real offline CLI bootstraps its catalog from a tracked tree with no node_modules',async t=>{
  const scratch=testScratch(t,'catalog-empty-install'),tree=join(scratch,'tree'),shared=join(scratch,'shared'),source=fileURLToPath(new URL('../..',import.meta.url)),env=fixtureEnvironment(t);
  mkdirSync(tree);mkdirSync(join(shared,'.git'),{recursive:true});
  const common=spawnTest('git',gitArguments(['rev-parse','--path-format=absolute','--git-common-dir']),{cwd:source,env,encoding:'utf8'});assert.equal(common.status,0,common.stderr);
  copyModuleClosure(['tooling/inputs/dependency-inputs.ts'],tree);
  const current=await withPackageManager(source,{},manager=>identity(source,manager));
  const cache=privateDependencyCache(t,shared,{shared:dirname(common.stdout.trim()),identity:current});
  const dependencyEnv=oracleWorkspaceEnvironment(t,cache,env);
  // Copy the installation owner's actual pinning inputs, including workspace
  // manifests, so this is the real frozen install rather than a stand-in SDK.
  for(const row of current.inputs)if(row.sha256!=='absent'){
    const output=join(tree,row.path);mkdirSync(dirname(output),{recursive:true});writeFileSync(output,readFileSync(join(source,row.path)));
  }
  writeFileSync(join(tree,'.gitignore'),'node_modules/\n');
  const git=(args:string[])=>{const result=spawnTest('git',gitArguments(args),{cwd:tree,env,encoding:'utf8'});assert.equal(result.status,0,result.stderr);};
  git(['init','-q']);git(['add','.']);git(['-c','user.name=catalog control','-c','user.email=control@example.invalid','commit','-qm','tracked empty installation']);
  assert.equal(existsSync(join(tree,'node_modules')),false);
  const result=spawnTest(process.execPath,['tooling/inputs/dependency-inputs.ts','--offline',shared,tree],{cwd:tree,env:dependencyEnv,encoding:'utf8',maxBuffer:64<<20});
  assert.equal(result.status,0,result.stdout+result.stderr);
  const trust=installationCatalogTrust(shared,tree,dependencyEnv);assert.ok(trust);
  const catalog=readDependencyCatalog(trust,tree);assert.equal(catalog.state,'current');
  if(catalog.state==='current')assert.ok(catalog.catalog.packages.some(row=>row.name==='typescript'));
});

test("dependency preparation and old-paths accept a tracked inventory larger than 1 MiB",async t=>{
  const scratch=testScratch(t,"nts-dependency-inventory");
  const root=join(scratch,"shared"),tree=join(scratch,"tree");
  mkdirSync(join(root,'.git'),{recursive:true});mkdirSync(tree);
  const env=oracleWorkspaceEnvironment(t,privateDependencyCache(t,root));
  const git=(...args:string[])=>{
    const result=spawnTest("git",gitArguments(args),{cwd:tree,encoding:"utf8",maxBuffer:Infinity});
    assert.equal(result.status,0,result.error?.message??result.stderr);return result.stdout;
  };
  git("init","--quiet");
  writeFileSync(join(tree,"package.json"),JSON.stringify({name:"large-inventory-control",private:true,packageManager:"pnpm@10.15.0"}));
  writeFileSync(join(tree,'.gitignore'),'node_modules/\n');
  writeFileSync(join(tree,"pnpm-lock.yaml"),"lockfileVersion: '9.0'\nsettings:\n  autoInstallPeers: true\n  excludeLinksFromLockfile: false\nimporters:\n  .: {}\n");
  await withPackageManager(tree,{},manager=>manager.run(["install","--offline","--lockfile-only","--ignore-scripts"]));
  mkdirSync(join(tree,"inventory"));
  for(let i=0;i<5000;i++)writeFileSync(join(tree,"inventory",`${"x".repeat(210)}-${i}.txt`),"");
  const tracked=join(tree,"fixture/node_modules/source.txt");
  mkdirSync(join(tree,"fixture/node_modules"),{recursive:true});writeFileSync(tracked,"tracked source\n");
  git("add","--all");
  const inventoryBytes=Buffer.byteLength(git("ls-files","-z"));
  assert.ok(inventoryBytes>1024*1024,"the preparation must cross Node's default output ceiling");
  t.diagnostic(`tracked inventory: ${inventoryBytes} bytes`);
  const stale=join(tree,"node_modules/stale.txt");
  mkdirSync(join(tree,"node_modules"));writeFileSync(stale,"old installation\n");
  const identity=await installDependencies(root,tree,{env});
  assert.match(identity!,/^[0-9a-f]{64}$/);
  assert.equal(existsSync(stale),false);
  assert.equal(readFileSync(tracked,"utf8"),"tracked source\n");
  assert.equal(JSON.parse(readFileSync(join(tree,"package.json"),"utf8")).name,"large-inventory-control");
  const trust=installationCatalogTrust(root,tree,env);assert.ok(trust);
  const catalog=readDependencyCatalog(trust,tree);assert.equal(catalog.state,'current');
  if(catalog.state==='current')assert.equal(catalog.catalog.identity.key,identity);
  const originalLock=readFileSync(join(tree,'pnpm-lock.yaml'));
  writeFileSync(join(tree,'pnpm-lock.yaml'),Buffer.concat([originalLock,Buffer.from('\n# changed lock input\n')]));
  const staleCatalog=readDependencyCatalog(trust,tree);assert.equal(staleCatalog.state,'pending');
  if(staleCatalog.state==='pending')assert.match(staleCatalog.reason,/pin changed: pnpm-lock.yaml/);
  writeFileSync(join(tree,'pnpm-lock.yaml'),originalLock);
  rmSync(installationCatalogPath(root,tree,env));
  assert.equal(installationCatalogTrust(root,tree,env),null);
  assert.equal(readDependencyCatalog(trust,tree).state,'pending');
  assert.equal(await installDependencies(root,tree,{env}),identity,'a current old installation still enters the verified offline owner');
  const backfilled=installationCatalogTrust(root,tree,env);assert.ok(backfilled);
  assert.equal(readDependencyCatalog(backfilled,tree).state,'current','an ordinary call backfills the missing catalog after verification');
  const oldPaths=spawnTest(process.execPath,[new URL("../migrate/old-paths.ts",import.meta.url).pathname],{cwd:tree,encoding:"utf8"});
  assert.equal(oldPaths.status,0,oldPaths.error?.message??oldPaths.stderr);
  assert.match(oldPaths.stdout,/0 file\(s\) under an old root, 0 line\(s\) naming one/);
});

for(const sameSource of [false,true])for(const mutation of ['clean','dirty','unrelated'] as const)test(`catalog publication fences ${mutation} changes with ${sameSource?'one source root':'independent target pins'}`,async t=>{
  const scratch=testScratch(t,'nts-catalog-generation'),shared=join(scratch,'shared'),producer=join(scratch,'producer'),tree=sameSource?producer:join(scratch,'tree');
  for(const path of new Set([shared,tree,producer]))mkdirSync(path);
  mkdirSync(join(shared,'.git'));
  const env=oracleWorkspaceEnvironment(t,privateDependencyCache(t,shared));
  copyModuleClosure(['tooling/inputs/dependency-inputs.ts'],producer);
  writeFileSync(join(tree,'package.json'),JSON.stringify({name:'catalog-generation-control',private:true,packageManager:'pnpm@10.15.0'}));
  writeFileSync(join(tree,'.gitignore'),'node_modules/\n');
  writeFileSync(join(tree,'pnpm-lock.yaml'),"lockfileVersion: '9.0'\nsettings:\n  autoInstallPeers: true\n  excludeLinksFromLockfile: false\nimporters:\n  .: {}\n");
  const init=spawnTest('git',gitArguments(['init','--quiet']),{cwd:tree,encoding:'utf8'});assert.equal(init.status,0,init.stderr);
  await withPackageManager(tree,{},manager=>manager.run(['install','--offline','--lockfile-only','--ignore-scripts']));
  for(const args of [['init','-q'],['add','.'],['-c','user.name=catalog control','-c','user.email=control@example.invalid','commit','-qm','tracked producer']]){
    const result=spawnTest('git',gitArguments(args),{cwd:producer,encoding:'utf8'});assert.equal(result.status,0,result.stderr);
  }
  const leaf=join(producer,'tooling/inputs/dependency-inventory.ts'),before=readFileSync(leaf,'utf8');
  if(mutation==='dirty')writeFileSync(leaf,before+'\n// pre-existing dirty producer bytes\n');
  const changed=mutation==='unrelated'?join(producer,'unrelated-output.txt'):leaf;
  const query=pathToFileURL(join(producer,'tooling/inputs/dependency-inputs.ts')).href+'?generation-control';
  const supplied='data:text/javascript,'+encodeURIComponent(`
    import {withPackageManager as actual} from ${JSON.stringify(new URL('./package-manager.ts',import.meta.url).href)};
    import {writeFileSync,readFileSync} from 'node:fs';
    export async function withPackageManager(tree,options,operation){return actual(tree,options,manager=>operation({...manager,run:async args=>{
      const result=await manager.run(args);
      if(args[0]==='install'&&args.includes('--frozen-lockfile'))writeFileSync(${JSON.stringify(changed)},${mutation==='unrelated'?JSON.stringify('unrelated output created during installation'):"readFileSync("+JSON.stringify(leaf)+",'utf8')+'\\n// controlled producer edit\\n'"});
      return result;
    }}));}
  `);
  const hooks=registerHooks({resolve(specifier,context,next){
    if(context.parentURL===query&&specifier==='./package-manager.ts')return {url:supplied,shortCircuit:true};
    if(context.parentURL===query&&specifier==='../gate/module-closure.ts')return {url:new URL('../gate/module-closure.ts',import.meta.url).href,shortCircuit:true};
    return next(specifier,context);
  }});
  try{
    const {installDependencies:subject}=await import(query);
    if(mutation==='unrelated'){
      assert.match((await subject(shared,tree,{env}))!,/^[a-f0-9]{64}$/);
      assert.equal(readFileSync(changed,'utf8'),'unrelated output created during installation');
      assert.ok(existsSync(installationCatalogPath(shared,tree,env)),'unrelated output cannot invalidate unchanged producer code');
    }else{
      await assert.rejects(subject(shared,tree,{env}),/catalog producer source changed during installation/);
      assert.notEqual(readFileSync(leaf,'utf8'),before,'the real await boundary performed the private edit');
      assert.equal(existsSync(installationCatalogPath(shared,tree,env)),false,'no new recipe bytes can certify the older producer work');
    }
  }finally{hooks.deregister();}
});

test('a tree\'s catalog state: current, stale by a changed pin with the command that republishes it, and none without a package graph',t=>{
  const fixture=installedCatalogFixture(t),shared='/shared-checkout';
  const current=installationCatalogState(shared,fixture.root,fixture.trust);
  assert.equal(current.state,'current');
  fixture.put('recipe.ts','// a rebased producer input\n');
  const stale=installationCatalogState(shared,fixture.root,fixture.trust);
  assert.deepEqual(stale,{state:'stale',message:`installation catalog pin changed: recipe.ts; publish with node tooling/inputs/linker.ts work "${shared}" "${fixture.root}"`});
  assert.deepEqual(installationCatalogState(shared,fixture.root,null),{state:'stale',message:`installation catalog is missing; publish with node tooling/inputs/linker.ts work "${shared}" "${fixture.root}"`});
  const scratch=testScratch(t,'catalog-no-graph');
  assert.deepEqual(installationCatalogState(shared,scratch,null),{state:'none'},'a tree that installs nothing owes no catalog');
});

const EMPTY_LOCK="lockfileVersion: '9.0'\nsettings:\n  autoInstallPeers: true\n  excludeLinksFromLockfile: false\nimporters:\n  .: {}\n";
async function emptyGraph(t:import('node:test').TestContext,tree:string,tracked:boolean):Promise<void>{
  mkdirSync(tree);
  writeFileSync(join(tree,'package.json'),JSON.stringify({name:'receipt-control',private:true,packageManager:'pnpm@10.15.0'}));
  writeFileSync(join(tree,'pnpm-lock.yaml'),EMPTY_LOCK);
  if(tracked){
    writeFileSync(join(tree,'.gitignore'),'node_modules/\n');
    const init=spawnTest('git',gitArguments(['init','--quiet']),{cwd:tree,env:fixtureEnvironment(t),encoding:'utf8'});assert.equal(init.status,0,init.stderr);
  }
  await withPackageManager(tree,{},manager=>manager.run(['install','--offline','--lockfile-only','--ignore-scripts']));
}
const pathKey=(path:string)=>createHash('sha256').update(realpathSync(path)).digest('hex');

test('a checkout keeps one receipt pair with its writer fence, a run image publishes none, and two checkouts on one stripe install concurrently',async t=>{
  const scratch=testScratch(t,'dependency-receipts'),shared=join(scratch,'shared');
  mkdirSync(join(shared,'.git'),{recursive:true});
  const cache=privateDependencyCache(t,shared),env=oracleWorkspaceEnvironment(t,cache);
  const checkout=join(scratch,'checkout-0');await emptyGraph(t,checkout,true);
  const lock=dependencyLockPath(cache.path,'tree',pathKey(checkout));
  // A second checkout whose path key shares the first one's tree stripe.
  let other='';for(let i=1;!other;i++){const path=join(scratch,'checkout-'+i);mkdirSync(path);if(dependencyLockPath(cache.path,'tree',pathKey(path))===lock)other=path;rmSync(path,{recursive:true});}
  await emptyGraph(t,other,true);
  const listing=()=>({trees:readdirSync(join(cache.path,'trees')).sort(),locks:readdirSync(join(cache.path,'locks')).sort()});
  const [key,otherKey]=await Promise.all([installDependencies(shared,checkout,{env}),installDependencies(shared,other,{env})]);
  assert.match(key!,/^[0-9a-f]{64}$/);assert.equal(otherKey,key);
  const pairs=[checkout,other].flatMap(tree=>[pathKey(tree)+'.catalog.json',pathKey(tree)+'.json']).sort();
  const first=listing();
  assert.deepEqual(first,{trees:pairs,locks:[basename(lock)]},'one pair per checkout, no per-tree lock inode');
  for(const tree of [checkout,other])assert.equal(JSON.parse(readFileSync(installationIdentityPath(shared,tree,env),'utf8')).writer,DEPENDENCY_RECEIPT_WRITER);
  assert.equal(await installDependencies(shared,checkout,{env}),key);
  assert.deepEqual(listing(),first,'a reinstall replaces its pair in place');
  const image=join(scratch,'image');await emptyGraph(t,image,false);
  assert.equal(await installRunImage(shared,image,{env,expectedIdentityKey:key!}),key);
  assert.deepEqual(listing(),first,'a run image publishes no tree receipt and takes no shared lock');
  const used=join(scratch,'used-image');await emptyGraph(t,used,false);mkdirSync(join(used,'node_modules'));
  await assert.rejects(installRunImage(shared,used,{env,expectedIdentityKey:key!}),/a run image installs only into a fresh tree/);
  await assert.rejects(installRunImage(shared,image,{env,expectedIdentityKey:'0'.repeat(64)}),/exact selected install inputs/);
});

test('dependency locks are a fixed stripe population with one acquisition order, and a same-stripe waiter never blocks the event loop',async t=>{
  const cache=testScratch(t,'dependency-lock-stripes'),noop=async()=>{};
  const keys=Array.from({length:130},(_,i)=>createHash('sha256').update(String(i)).digest('hex'));
  for(const key of keys){await lockedDependency(cache,'tree',key,noop);await lockedDependency(cache,'identity',key,noop);}
  const files=readdirSync(join(cache,'locks'));
  assert.ok(files.every(name=>/^(?:tree|identity)-[0-3][0-9a-f]\.lock$/.test(name)),files.join(' '));
  for(const kind of ['tree','identity'])assert.ok(files.filter(name=>name.startsWith(kind+'-')).length<=DEPENDENCY_LOCK_STRIPES);
  const [a,b]=keys as [string,string];
  await lockedDependency(cache,'tree',a,()=>lockedDependency(cache,'identity',b,noop));
  await assert.rejects(lockedDependency(cache,'identity',a,()=>lockedDependency(cache,'tree',b,noop)),/never taken while an identity lock is held/);
  await assert.rejects(lockedDependency(cache,'tree',a,()=>lockedDependency(cache,'tree',b,noop)),/already holds its tree dependency lock/);
  await assert.rejects(lockedDependency(cache,'identity',a,()=>lockedDependency(cache,'identity',a,noop)),/already holds its identity dependency lock/);
  const one='aa'+'0'.repeat(62),two='ea'+'0'.repeat(62),events:string[]=[];
  assert.equal(dependencyLockPath(cache,'tree',one),dependencyLockPath(cache,'tree',two));
  let release!:()=>void;const held=new Promise<void>(resolve=>{release=resolve;});
  const first=lockedDependency(cache,'tree',one,async()=>{events.push('one in');await held;events.push('one out');});
  await waitFor('the first stripe holder',()=>events.includes('one in'));
  // The second holder's first attempt runs now and fails; it then waits, and
  // this chain still runs real I/O turns on the same event loop meanwhile.
  const second=lockedDependency(cache,'tree',two,async()=>{events.push('two in');});
  for(let turn=0;turn<20;turn++)await readFile(join(cache,'locks',basename(dependencyLockPath(cache,'tree',one))));
  assert.deepEqual(events,['one in'],'the second holder waits for the first');
  release();await Promise.all([first,second]);
  assert.deepEqual(events,['one in','one out','two in']);
});
