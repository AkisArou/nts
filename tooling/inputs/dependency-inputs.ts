import {gitArguments} from "../gate/git-arguments/main.ts";
import {runAsCommand} from "../differential/command-entry/main.ts";
// Registry bytes are acquired before submission; every reader installs frozen
// and offline into its own tree. No installed tree is an input of another.
import {createHash} from "node:crypto";
import {execFileSync} from "node:child_process";
import {constants,cpSync,existsSync,lstatSync,mkdirSync,mkdtempSync,readFileSync,realpathSync,rmSync} from "node:fs";
import {userInfo} from "node:os";
import {AsyncLocalStorage} from "node:async_hooks";
import {dirname,join,relative,resolve,sep} from "node:path";

import {setTimeout as pause} from "node:timers/promises";
import {ToolingInstrumentError,publishToolingFailure} from "../gate/step-result.ts";
import {GateResource} from "../gate/gate-resource.ts";
import {durableRecord} from "../gate/durable-record.ts";
import {withPackageManager,type PackageManager} from "./package-manager.ts";
import {fileURLToPath} from 'node:url';
import {moduleGraph} from '../gate/module-closure.ts';
import {sourceState,assertSourceState} from './dependency-source-state.ts';
import {dependencySourceCandidates} from './dependency-source-candidates.ts';
import {DEPENDENCY_ROOT_INPUTS,installationBinPaths} from './dependency-input-names.ts';
export {DEPENDENCY_ROOT_INPUTS} from './dependency-input-names.ts';
import {executableModuleSource} from '../gate/reader-inputs/main.ts';
import {installationCatalog,installationCatalogBytes,dependencyHash,readDependencyCatalog,type DependencyCatalog,type DependencyCatalogTrust} from './dependency-catalog.ts';
import {dependencyPackageContent} from './dependency-inventory.ts';
import {FIXTURE_DEPENDENCY_CACHE,FIXTURE_ENVIRONMENT} from '../gate/cache-capabilities.ts';
import type {Context} from '../gate/environment-types.ts';
import {ENVIRONMENT_CONTEXT} from '../differential/oracle-seal/main.ts';

const digest=(data:string|Buffer)=>createHash("sha256").update(data).digest("hex");
const fixtureCachePath=(root:string)=>join(root,'.git','nts-dependencies');
function fixtureContext(env:NodeJS.ProcessEnv):Context|undefined{
  if(env[FIXTURE_ENVIRONMENT]!=='1')return undefined;
  const context:Context|null=JSON.parse(env[ENVIRONMENT_CONTEXT]??'null');
  if(context?.report?.version===1&&typeof context.report.canonical==='boolean'&&context.owned?.[FIXTURE_ENVIRONMENT]==='1')return context;
  return undefined;
}

function privateDependencyDirectory(path:string):string{
  if(!lstatSync(path).isDirectory()||realpathSync(path)!==path)
    throw Error(`${FIXTURE_DEPENDENCY_CACHE} requires a private directory at ${path}`);
  return path;
}
function readDependencyCache(root:string,env:NodeJS.ProcessEnv):string {
  root=realpathSync(root);
  const raw=env[FIXTURE_DEPENDENCY_CACHE];
  const path=fixtureCachePath(root);
  if(raw===undefined){
    if(existsSync(path))throw Error(`${FIXTURE_DEPENDENCY_CACHE} is missing for checkout ${root}`);
    return join(userInfo().homedir,".cache/nts-dependencies",digest(root));
  }
  if(fixtureContext(env)?.owned[FIXTURE_DEPENDENCY_CACHE]!==raw)
    throw Error(`${FIXTURE_DEPENDENCY_CACHE} requires an owned fixture environment`);
  if(raw!==root)throw Error(`${FIXTURE_DEPENDENCY_CACHE} belongs to ${raw}; requested checkout ${root}`);
  return privateDependencyDirectory(path);
}
/** Fixtures may read dependencies acquired by the real checkout. Every write
 * in an owned test environment needs the fixture checkout's cache grant. */
function writableDependencyCache(root:string,env:NodeJS.ProcessEnv):string{
  if(env[FIXTURE_DEPENDENCY_CACHE]===undefined&&(fixtureContext(env)||fixtureContext(process.env)))
    throw Error(`${FIXTURE_DEPENDENCY_CACHE} is missing for checkout ${realpathSync(root)}`);
  return readDependencyCache(root,env);
}
/** A raw cache path can be used to write. Test callers supply the same
 * private cache grant as the linker child that uses it. */
export function dependencyCache(root:string,env=process.env):string{
  return writableDependencyCache(root,env);
}
const receiptBase=(cache:string,canonicalTree:string)=>join(cache,'trees',digest(canonicalTree));
const identityPath=(cache:string,tree:string)=>receiptBase(cache,realpathSync(tree))+'.json';
const catalogPath=(cache:string,tree:string)=>receiptBase(cache,realpathSync(tree))+'.catalog.json';
export function installationIdentityPath(root:string,tree:string,env=process.env):string{
  return identityPath(writableDependencyCache(root,env),tree);
}
export function installationCatalogPath(root:string,tree:string,env=process.env):string{
  return catalogPath(writableDependencyCache(root,env),tree);
}
export function fixtureDependencyCache(root:string,canonical:(root:string)=>string=realpathSync){
  root=canonical(root);
  const path=fixtureCachePath(root),catalog=receiptBase(path,root)+'.catalog.json';
  return {path,catalog,owned:{[FIXTURE_ENVIRONMENT]:'1',[FIXTURE_DEPENDENCY_CACHE]:root}};
}
/** Only the real source owner discovers this; endpoints receive it by value. */
export function installationCatalogTrust(root:string,tree:string,env=process.env):DependencyCatalogTrust|null{
  return catalogTrust(catalogPath(readDependencyCache(root,env),tree));
}
function catalogTrust(catalogPath:string):DependencyCatalogTrust|null{
  try{return {catalogPath,catalogSha256:dependencyHash(installationCatalogBytes(catalogPath))};}
  catch(error){if((error as NodeJS.ErrnoException).code==='ENOENT')return null;throw error;}
}
/** The paths `tree`'s installation catalog pins, its identity inputs and
 * recipe modules: an installed package's bytes are authenticated through
 * them. Empty for a tree with no package graph; null when the catalog is not
 * current, so a caller cannot tell which paths an installation reads. */
export function installationPins(tree:string,trust:DependencyCatalogTrust|null):ReadonlySet<string>|null{
  const state=installationCatalogState(tree,tree,trust);
  return state.state==='none'?new Set():state.state==='current'?new Set([...state.catalog.identity.inputs,...state.catalog.recipes].map(row=>row.path)):null;
}
/** The one command that publishes a tree's installation catalog. */
export function installationCatalogPublication(root:string,tree:string):string{
  return `node tooling/inputs/linker.ts work ${JSON.stringify(root)} ${JSON.stringify(tree)}`;
}
/**
 * Whether `tree`'s installed packages are the ones its catalog authenticates,
 * read through the same owner every consumer reads them with. A tree with no
 * package graph installs nothing and owes no catalog; a missing or stale one
 * names the command that publishes it. A malformed catalog throws.
 */
export function installationCatalogState(shared:string,tree:string,trust?:DependencyCatalogTrust|null,env?:NodeJS.ProcessEnv):
  {state:'current';catalog:DependencyCatalog}|{state:'none'}|{state:'stale';message:string}{
  if(!hasDependencies(tree))return {state:'none'};
  const result=readDependencyCatalog(trust===undefined?installationCatalogTrust(shared,tree,env):trust,tree);
  return result.state==='current'?result:{state:'stale',message:`${result.reason}; publish with ${installationCatalogPublication(shared,tree)}`};
}
/** Acquisition pins authenticate the catalog; only runtime bytes identify behavior. */
export function installationRuntimeContent(tree:string):string{
  const shared=dirname(git(tree,'rev-parse','--path-format=absolute','--git-common-dir'));
  const result=installationCatalogState(shared,tree);
  if(result.state==='none')throw failure(`${tree} has no package graph to identify`);
  if(result.state==='stale')throw failure(result.message);
  return dependencyPackageContent(result.catalog.entries);
}
const failure=(message:string)=>new ToolingInstrumentError("tooling-setup",`dependency inputs: ${message}`);
function gitBytes(repo:string,...args:string[]):string {
  // Repository inventories grow with the corpus, not a subprocess buffer cap.
  return execFileSync("git",gitArguments(args),{cwd:repo,encoding:"utf8",maxBuffer:Infinity,stdio:["ignore","pipe","pipe"]});
}
const git=(repo:string,...args:string[])=>gitBytes(repo,...args).trim();
/** One code-membership owner for installation and staged producer fixtures.
 * Scheduling observations and other data assets do not produce package bytes;
 * installation data is bound independently by identity.inputs. Imported data
 * can be rewritten by other tools (scheduling histories, for example):
 * this fence identifies the code that ran, rather than that mutable data. */
export function dependencyRecipeModules(source:string):string[]{
  const graph=moduleGraph({sourceRoot:source});
  try{return graph.describe(['tooling/inputs/dependency-inputs.ts']).moduleFiles.filter(executableModuleSource);}
  finally{graph.close();}
}
function hasDependencies(tree:string):boolean {
  if(!existsSync(join(tree,"pnpm-lock.yaml"))) {
    if(existsSync(join(tree,"package.json")))throw failure(`missing pnpm-lock.yaml in ${tree}`);
    return false; // Non-JavaScript scratch repositories have no package graph.
  }
  return true;
}
/** Dependency locks come from a fixed population: one stripe per kind and
 * key prefix, never an inode per tree or identity. One operation holds at most
 * one stripe of each kind, and a tree stripe is never taken while an identity
 * stripe is held, so no two processes can wait on each other's stripes.
 * Unrelated keys on one stripe only serialize; a waiter polls without blocking. */
export const DEPENDENCY_LOCK_STRIPES=64;
type LockKind='tree'|'identity';
export function dependencyLockPath(cache:string,kind:LockKind,key:string):string{
  if(!/^[0-9a-f]{64}$/.test(key))throw failure(`dependency lock key is not a sha256: ${key}`);
  return join(cache,'locks',`${kind}-${(parseInt(key.slice(0,2),16)%DEPENDENCY_LOCK_STRIPES).toString(16).padStart(2,'0')}.lock`);
}
const heldLocks=new AsyncLocalStorage<readonly LockKind[]>();
export async function lockedDependency<T>(cache:string,kind:LockKind,key:string,operation:()=>Promise<T>):Promise<T> {
  const held=heldLocks.getStore()??[],path=dependencyLockPath(cache,kind,key);
  if(held.includes(kind))throw failure(`this operation already holds its ${kind} dependency lock`);
  if(kind==='tree'&&held.includes('identity'))throw failure('a tree dependency lock is never taken while an identity lock is held');
  let lock:GateResource|null;
  while(!(lock=GateResource.tryAcquire(path)))await pause(100);
  try{return await heldLocks.run([...held,kind],operation);}finally{lock.close();}
}
/** Written into each checkout's identity record. Older writers omit it, which
 * names their receipts; their readers check only the record's version. */
export const DEPENDENCY_RECEIPT_WRITER=2;
import type {Identity} from './dependency-identity.ts';
const liveIdentityInputs={
  read:(file:string)=>readFileSync(file),
  realpath:(file:string)=>realpathSync(file),
  regularFile:(file:string)=>{
    try{return lstatSync(file).isFile();}
    catch(error){if((error as NodeJS.ErrnoException).code==='ENOENT')return undefined;throw error;}
  },
  runtime:{node:process.versions.node,platform:process.platform,arch:process.arch} as Pick<Identity,'node'|'platform'|'arch'>,
};
export async function identity(tree:string,manager:PackageManager,inputs=liveIdentityInputs):Promise<Identity> {
  const version=(await manager.run(["--version"])).trim();
  const manifest=JSON.parse(inputs.read(join(tree,"package.json")).toString('utf8'));
  const expected=manager.pin.version;
  if(!expected||version!==expected)throw failure(`packageManager ${String(manifest.packageManager)} requires pnpm ${expected??"with an exact version"}, observed ${version}`);
  const projects=JSON.parse(await manager.run(["--recursive","--include-workspace-root","list","--depth=-1","--json"])) as {path:string}[];
  const importers=[...new Set([".",...projects.map(project=>{
    const path=relative(tree,inputs.realpath(project.path));
    if(path===".."||path.startsWith(".."+sep)||resolve(tree,path)===dirname(tree))throw failure("pnpm reported a workspace outside its tree");
    return path||".";
  })])].sort();
  const bins=importers.flatMap(path=>{const manifest=join(path,'package.json');return installationBinPaths(manifest,inputs.read(join(tree,manifest)).toString('utf8'));});
  const files=[...new Set([...DEPENDENCY_ROOT_INPUTS,...importers.flatMap(path=>[join(path,"package.json"),join(path,".npmrc")]),...bins])].sort();
  const identityInputs=files.map(path=>{
    const file=join(tree,path),present=inputs.regularFile(file);
    if(present===false)throw failure('installation input is not a regular file: '+path);
    return {path,sha256:present?digest(inputs.read(file)):'absent'};
  });
  const value={version:2 as const,pnpm:version,manager:"sha512."+manager.pin.sha512,...inputs.runtime,inputs:identityInputs,importers};
  return {...value,key:digest(JSON.stringify(value))};
}
export function dependencyStorePath(cache:string,id:Pick<Identity,'pnpm'|'platform'|'arch'>):string {
  return join(cache,`pnpm-${id.pnpm}-${id.platform}-${id.arch}`,"store");
}
/** Seed a fixture from acquired bytes without handing it a writable cache path. */
export function copyAcquiredDependencyStore(shared:string,fixture:string,id:Pick<Identity,'pnpm'|'platform'|'arch'>):void{
  const source=readDependencyCache(shared,process.env);
  const destination=privateDependencyDirectory(fixtureCachePath(realpathSync(fixture)));
  cpSync(dependencyStorePath(source,id),dependencyStorePath(destination,id),
    {recursive:true,dereference:true,mode:constants.COPYFILE_FICLONE});
}
const recordAt=(cache:string,id:Identity)=>join(cache,"identities",id.key+".json");
function assertPrivate(root:string,tree:string):void {
  if(realpathSync(root)===realpathSync(tree))throw failure("prepare a private tree; the shared checkout is never an installation target");
}
/** The installer's writable dependency roots, including previous importers. */
export function installationRoots(files: readonly string[], importers: readonly string[]): string[] {
  const owners=new Set(importers),tracked=new Set<string>();
  for(const file of files) {
    const parts=file.split("/");
    const at=parts.indexOf("node_modules");if(at>=0)tracked.add(parts.slice(0,at+1).join("/"));
    for(let directory=dirname(file);directory!==".";directory=dirname(directory))owners.add(directory);
  }
  const roots:string[]=[];
  for(const importer of owners) {
    const path=join(importer,"node_modules");
    if([...tracked].some(source=>path===source||path.startsWith(source+sep))) {
      if(importers.includes(importer))throw failure(`an install target is tracked source: ${path}`);
      continue;
    }
    roots.push(path);
  }
  return roots;
}
function removeModules(tree:string,importers:string[]):void {
  const files=execFileSync("git",gitArguments(["ls-files","-z"]),{cwd:tree,encoding:"utf8",maxBuffer:Infinity}).split("\0").filter(Boolean);
  for(const relativePath of installationRoots(files,importers)) {
    const path=join(tree,relativePath);
    if(existsSync(dirname(path))) {
      const parent=realpathSync(dirname(path));
      if(parent!==tree&&!parent.startsWith(tree+sep))throw failure(`module directory escapes its tree: ${path}`);
    }
    // rm removes a symlink itself. It must never traverse main's old link.
    if(existsSync(path)||(()=>{try{return lstatSync(path).isSymbolicLink();}catch(error){if((error as NodeJS.ErrnoException).code==="ENOENT")return false;throw error;}})())rmSync(path,{recursive:true,force:true});
  }
}

/** The only online path, run on an immutable archive, never main or a caller's tree. */
export async function acquireRevision(root:string,repo:string,revision:string,env=process.env):Promise<string|undefined> {
  const cache=writableDependencyCache(root,env),parent=join(cache,"acquiring");mkdirSync(parent,{recursive:true});
  const scratch=mkdtempSync(join(parent,"revision-")),tree=join(scratch,"tree"),archive=join(scratch,"source.tar");mkdirSync(tree);
  try {
    const sha=git(repo,"rev-parse","--verify",`${revision}^{commit}`);
    git(repo,"archive","--format=tar",`--output=${archive}`,sha);
    execFileSync("tar",["-xf",archive,"-C",tree]);rmSync(archive);
    if(!hasDependencies(tree))return;
    return await withPackageManager(tree,{acquire:true},async manager=>{
      const id=await identity(tree,manager);
      return await lockedDependency(cache,"identity",id.key,async()=>{
        const record=recordAt(cache,id);
        if(existsSync(record)) {
          const previous=JSON.parse(readFileSync(record,"utf8"));
          if(previous.version!==1||previous.acquired!==true||JSON.stringify(previous.identity)!==JSON.stringify(id))throw failure("dependency identity record changed");
        }
        // A record is provenance, not proof that regenerable content still
        // exists. pnpm validates the store and acquires any missing bytes.
        await manager.run(["fetch","--frozen-lockfile","--ignore-scripts","--verify-store-integrity","--fetch-retries=0","--store-dir",dependencyStorePath(cache,id),"--reporter=append-only"]);
        const after=await identity(tree,manager);
        if(after.key!==id.key) {
          const changed=after.inputs.filter(file=>id.inputs.find(old=>old.path===file.path)?.sha256!==file.sha256).map(file=>file.path);
          throw failure(`dependency inputs changed during acquisition: ${changed.join(", ")||"workspace inventory"}`);
        }
        durableRecord(record,{version:1,identity:id,source:sha,acquired:true});
        return id.key;
      });
    });
  }finally{rmSync(scratch,{recursive:true,force:true});}
}

/** Prepare all preflight endpoints before a selector or the gate reads them. */
export async function acquireSubmission(root:string,tree:string,sha:string,env=process.env):Promise<void> {
  try {
    if(!hasDependencies(tree))return;
    await acquireRevision(root,tree,sha,env);
    const base=git(root,"merge-base","main",sha),main=git(root,"rev-parse","main");
    for(const revision of new Set([base,main]))if(revision!==sha)await acquireRevision(root,root,revision,env);
  }catch(error){throw error instanceof ToolingInstrumentError?error:failure(String(error));}
}

type InstallOptions={managerWorkers?:1;packageImportMethod?:'copy';expectedIdentityKey?:string;env?:NodeJS.ProcessEnv};
/** Install a checkout and publish its one receipt pair: the catalog its
 * readers authenticate installed bytes through, and its importer inventory.
 * A composed lock may be new; its acquired content union must resolve offline. */
export const installDependencies=(root:string,tree:string,options:InstallOptions={})=>install(root,tree,options,'checkout');
/** Install a run-owned image: a fresh tree its caller alone holds, so no
 * shared lock. It publishes no tree receipt; nothing reads an image's catalog. */
export const installRunImage=(root:string,tree:string,options:InstallOptions&{expectedIdentityKey:string})=>install(root,tree,options,'run');
async function install(root:string,tree:string,options:InstallOptions,owner:'checkout'|'run'):Promise<string|undefined> {
  tree=realpathSync(tree);
  if(!hasDependencies(tree))return;
  assertPrivate(root,tree);
  const cache=writableDependencyCache(root,options.env??process.env),checkout=owner==='checkout';
  const source=realpathSync(fileURLToPath(new URL('../..',import.meta.url))),sameSource=source===tree;
  if(!checkout&&sameSource)throw failure('a run image is never its producer checkout');
  // A fresh tree has no parser until installation finishes. Bind its source
  // state first; derive executable membership after the verified install.
  // A CLI producer executing in its target has one code generation, so both
  // roles share the same parser-free snapshot and final membership check.
  const candidates=dependencySourceCandidates(source),capturedProducer=sourceState(source,candidates),capturedTarget=checkout&&!sameSource?sourceState(tree,candidates):undefined;
  const run=()=>withPackageManager(tree,{workers:options.managerWorkers},async manager=>{
    const id=await identity(tree,manager),state=identityPath(cache,tree),catalog=catalogPath(cache,tree);
    if(options.expectedIdentityKey!==undefined&&id.key!==options.expectedIdentityKey)throw failure("archive does not contain the exact selected install inputs");
    if(checkout){
      let previous:string[]=[];
      if(existsSync(state)) {
        const record=JSON.parse(readFileSync(state,"utf8"));if(record.version!==1)throw failure("unsupported importer inventory");previous=record.importers;
        if(!Array.isArray(previous)||previous.some(p=>typeof p!=="string"||resolve(tree,p)!==tree&&!resolve(tree,p).startsWith(tree+sep)))throw failure("invalid previous importer inventory");
      }
      rmSync(catalog,{force:true});
      removeModules(tree,[...new Set([...previous,...id.importers])]);
    }else for(const modules of id.importers.map(path=>join(tree,path,'node_modules')))
      if(lstatSync(modules,{throwIfNoEntry:false}))throw failure(`a run image installs only into a fresh tree: ${modules} exists`);
    await manager.run(["install","--offline","--frozen-lockfile","--ignore-scripts","--verify-store-integrity","--store-dir",dependencyStorePath(cache,id),"--reporter=append-only",...(options.packageImportMethod?["--package-import-method="+options.packageImportMethod]:[])]);
    if((await identity(tree,manager)).key!==id.key)throw failure("dependency inputs changed during offline installation");
    const members=dependencyRecipeModules(source);
    const built=checkout?installationCatalog(tree,id,members.map(path=>{
      const present=existsSync(join(tree,path));
      return {path,sha256:present?dependencyHash(readFileSync(join(tree,path))):'absent'};
    })):undefined;
    if(checkout&&(await identity(tree,manager)).key!==id.key)throw failure('dependency inputs changed during catalog inventory');
    assertSourceState(source,capturedProducer,members,'producer');
    if(capturedTarget)assertSourceState(tree,capturedTarget,members,'target');
    if(built){
      durableRecord(catalog,built);
      durableRecord(state,{version:1,writer:DEPENDENCY_RECEIPT_WRITER,identity:id.key,importers:id.importers});
    }
    durableRecord(recordAt(cache,id),{version:1,identity:id,acquired:true});
    return id.key;
  });
  return checkout?lockedDependency(cache,'tree',digest(tree),run):run();
}

runAsCommand(import.meta.url,async()=>{
  const [mode,root,tree,revision,...extra]=process.argv.slice(2);
  try {
    if(!root||!tree||extra.length||!['--acquire','--offline'].includes(mode!))throw failure("usage: dependency-inputs.ts --acquire <shared> <source> <commit> | --offline <shared> <tree>");
    if(mode==="--acquire")await acquireSubmission(root,tree,revision??"HEAD");
    else await installDependencies(root,tree);
  }catch(error){const problem=error instanceof ToolingInstrumentError?error:failure(String(error));publishToolingFailure(problem);console.error(`instrument failure: ${problem.message}`);process.exitCode=2;}
});
