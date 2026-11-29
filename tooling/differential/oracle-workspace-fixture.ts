import {gitArguments} from "../gate/git-arguments/main.ts";
import {assignTestValues,fixtureEnvironment} from "../gate/test-environment.ts";
import assert from 'node:assert/strict';
// A synthetic gate is an independent source for its oracle. Its package
// graph is committed locally; only acquired registry bytes are shared.
import {execFileSync} from 'node:child_process';
import {constants,cpSync,mkdirSync,rmSync,symlinkSync,writeFileSync} from 'node:fs';
import {dirname,join,resolve} from 'node:path';
import {fileURLToPath,pathToFileURL} from 'node:url';
import {dependencyCache,dependencyRecipeModules,dependencyStorePath,fixtureDependencyCache,installationCatalogState,installationCatalogTrust} from '../inputs/dependency-inputs.ts';
import {dependencyHash,installationCatalogBytes} from '../inputs/dependency-catalog.ts';
import {copyModuleClosure} from '../gate/module-closure-fixture.ts';
import {RECIPE_SOURCES} from './oracle-runtime.ts';
import {installationInputs,installationStatusInputs} from '../gate/reader-inputs/main.ts';
import {gateEnvironment} from '../gate/canonical-environment.ts';
import {ENVIRONMENT_CONTEXT} from './oracle-seal/main.ts';

const pins=installationInputs(new URL('../..',import.meta.url));

export function assertOracleProducerSource(source:string,own:string):void{
  assert.equal(source,resolve(own,'tree'),'producer fixture source must be its acquired staged tree');
}

type Fixture={after(fn:()=>void):void};
type WorkspaceOptions={source?:string;mode:'staging'|'private';coldInstall?:boolean};

/** Carry the cache through an ordinary owned handoff for fixtures that call a
 * command directly, outside a runner that already constructs that handoff. */
export function oracleWorkspaceEnvironment(t:Fixture,cache:ReturnType<typeof fixtureDependencyCache>,base=fixtureEnvironment(t)):NodeJS.ProcessEnv{
  const env={...base};
  if(env[ENVIRONMENT_CONTEXT]){
    assignTestValues(env,{...cache.owned,NTS_CHECKERS:env.NTS_CHECKERS});
    return env;
  }
  const home=fixtureEnvironment(t).HOME!;
  return gateEnvironment({...env,HOME:home},{run:join(home,'.cache','dependency-cache'),owned:{...env,...cache.owned}}).env;
}

type StoreIdentity=Parameters<typeof dependencyStorePath>[1];
/** The one owner of a fixture's private dependency cache: inside the
 * fixture checkout's own Git directory, owner-only, removed with the test.
 * Offline installers write store metadata as well as catalogs and locks, so a
 * cold installer gets a copy of the source's registry bytes, never a writable
 * path into the shared cache. */
export function privateDependencyCache(t:Fixture,tree:string,store?:{shared:string;identity:StoreIdentity}):ReturnType<typeof fixtureDependencyCache>{
  const cache=fixtureDependencyCache(tree);
  mkdirSync(cache.path,{mode:0o700});
  t.after(()=>rmSync(cache.path,{recursive:true,force:true}));
  if(store)cpSync(dependencyStorePath(dependencyCache(store.shared),store.identity),dependencyStorePath(cache.path,store.identity),
    {recursive:true,dereference:true,mode:constants.COPYFILE_FICLONE});
  return cache;
}

export function oracleWorkspaceFixture(t:Fixture,tree:string,options:WorkspaceOptions&{mode:'staging'}):{metadata:string[];cache?:never};
export function oracleWorkspaceFixture(t:Fixture,tree:string,options:WorkspaceOptions&{mode:'private'}):{metadata:string[];cache:ReturnType<typeof fixtureDependencyCache>};
export function oracleWorkspaceFixture(t:Fixture,tree:string,{source=fileURLToPath(pins.url),mode,coldInstall}:WorkspaceOptions){
  if(mode==='staging'&&coldInstall)throw Error('an oracle fixture with a cold installer requires a private dependency cache');
  const git=(root:string,...args:string[])=>execFileSync('git',gitArguments(['-C',root,...args]),{encoding:'utf8',env:{...fixtureEnvironment(t),
    GIT_CONFIG_GLOBAL:'/dev/null',GIT_AUTHOR_NAME:'Oracle workspace fixture',GIT_AUTHOR_EMAIL:'oracle-fixture@invalid',
    GIT_COMMITTER_NAME:'Oracle workspace fixture',GIT_COMMITTER_EMAIL:'oracle-fixture@invalid'}}).trim();
  const shared=dirname(git(source,'rev-parse','--path-format=absolute','--git-common-dir'));
  const dependencyCatalog=installationCatalogTrust(shared,source);
  assert.ok(dependencyCatalog,'the oracle fixture source has an installation catalog');
  const sourceCatalog=installationCatalogState(shared,source,dependencyCatalog);
  assert.ok(sourceCatalog.state==='current',sourceCatalog.state==='stale'?sourceCatalog.message:'the oracle fixture source installs packages');
  // Preparation validates the selection population as well as selected pins.
  // This fixture explicitly reproduces both through their production owners.
  const metadata=copyModuleClosure([{...pins,url:pathToFileURL(source)},installationStatusInputs(pathToFileURL(source))],tree,{sourceRoot:source,dependencyCatalog});
  const modules=join(tree,'node_modules');
  symlinkSync(join(source,'node_modules'),modules,'dir');
  t.after(()=>rmSync(modules,{force:true}));
  // Runtime-read assets are not static imports. The reader's own bundle
  // declaration supplies the same recipe files to copied synthetic runners.
  copyModuleClosure(RECIPE_SOURCES.map(name=>'tooling/differential/'+name),tree,{sourceRoot:source,dependencyCatalog});
  const producer=dependencyRecipeModules(source);
  copyModuleClosure(producer,tree,{sourceRoot:source,dependencyCatalog});
  writeFileSync(join(tree,'.gitignore'),'tooling/\nnode_modules/\n');
  git(tree,'init','-q','-b','main');git(tree,'add','-f','.gitignore',...metadata,...producer);git(tree,'commit','-qm','owned oracle workspace');
  if(mode==='staging')return {metadata};
  const cache=privateDependencyCache(t,tree,coldInstall?{shared,identity:sourceCatalog.catalog.identity}:undefined);
  const bytes=installationCatalogBytes(dependencyCatalog.catalogPath);
  assert.equal(dependencyHash(bytes),dependencyCatalog.catalogSha256,'the catalog still authenticates the linked installation');
  mkdirSync(dirname(cache.catalog));
  writeFileSync(cache.catalog,bytes,{flag:'wx'});
  return {metadata,cache};
}
