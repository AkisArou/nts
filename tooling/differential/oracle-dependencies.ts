import type {Identity} from '../inputs/dependency-identity.ts';
import {gitArguments} from "../gate/git-arguments/main.ts";
import {registerCommandCloser,runAsCommand} from "./command-entry/main.ts";
// One run-owned, offline dependency image. The existing pinned pnpm provisioner
// owns registry integrity; an application installation is never a fallback.
import {createHash} from 'node:crypto';
import {dependencySealIdentity,dependencySealReady,ownsDependencyRun,capturedPackageMetadata,type DependencyRunSeal} from './oracle-filesystem.ts';
import {dependencyImageReady,liveSealIO,type DependencySealIO} from './oracle-seal/main.ts';
import {execFileSync} from 'node:child_process';
import {chmodSync,existsSync,lstatSync,mkdirSync,mkdtempSync,readFileSync,realpathSync,renameSync,rmSync,writeFileSync} from 'node:fs';
import {dirname,isAbsolute,join,relative,resolve,sep} from 'node:path';
import {fileURLToPath} from 'node:url';
import {setTimeout as pause} from 'node:timers/promises';
import {DEPENDENCY_ROOT_INPUTS,identity,installDependencies} from '../inputs/dependency-inputs.ts';
import {GateResource} from '../gate/gate-resource.ts';
import {managerPin,withPackageManager,type ManagerPin} from '../inputs/package-manager.ts';
import {activeCommand} from '../gate/active-command.ts';
import {TemporaryAdmission,type TemporaryAdmissionContext,type TemporaryWait} from '../gate/admission.ts';
import type {TemporaryDiskLease} from '../gate/disk-capacity.ts';
import {hostObservations,type HostObservations} from '../gate/host-observations.ts';
import {reserveJob} from '../gate/memory-ledger.ts';
import {MemoryRun} from '../census/worker-memory.ts';
import {createRunOracleImage,type RunTemporary} from '../gate/run-temporary.ts';
import {CaseBudgetError,ToolingInstrumentError} from '../gate/step-result.ts';
import {moduleGraph} from '../gate/module-closure.ts';
import {installationStatusInputs} from '../gate/reader-inputs/main.ts';
import {installationSelectionPath,installationStatusCandidates,installationStatusPaths} from '../inputs/dependency-input-names.ts';
export const INSTALLATION_STATUS_INPUTS=installationStatusInputs(new URL('../../',import.meta.url));
export {CaseBudgetError,ToolingInstrumentError};

const hash=(bytes:Buffer|string)=>createHash('sha256').update(bytes).digest('hex');
const inside=(root:string,path:string)=>{const part=relative(root,path);return !isAbsolute(part)&&part!=='..'&&!part.startsWith('..'+sep);};
export type DependencyCapability={seal?:DependencyRunSeal;parentImage?:DependencyCapability;temporary?:{owned:RunTemporary;home:string};version:1;source:string;sourceRevision:string;lockfileSha256:string;helperSha256:string;producerSha256:string;directory:string;admission:TemporaryAdmissionContext;ownerStep:string|null};
import {dependencyInventory,dependencyPackageInventory,dependencyImageMode,type DependencyEntry as Entry} from '../inputs/dependency-inventory.ts';
export {dependencyInventory,dependencyPackageInventory} from '../inputs/dependency-inventory.ts';
type InstallInputs={version:1;identity:Identity;paths:string[];selectionPaths:string[];treeRows:string[];treeSha256:string};
export type DependencyImage={version:1;source:string;sourceRevision:string;inputSet:InstallInputs;lockfileSha256:string;treeSha256:string;manager:ReturnType<typeof managerPin>;entries:Entry[];ownerStep:string|null;cost:{wallMs:number;selectionWallMs:number;userSeconds:number;systemSeconds:number;bytes:number;allocatedBytes:number;peakBytes:number;residentBudgetBytes:number;cpuBudgetSeconds:number;reservedBytes:number}};
function git(root:string,...args:string[]){return execFileSync('git',gitArguments(args),{cwd:root,encoding:'utf8',maxBuffer:Infinity}).trim();}
const CAPTURE_BYTES=2*2**30,CAPTURE_CPU_SECONDS=300;
// Actual independent-copy capture allocated 518,709,248 bytes. Reserve the
// next GiB before building; a larger image holds instead of publishing.
const CAPTURE_DISK_BYTES=2**30;
/** Cleanup must retain an earlier definite preparation classification and
 * both diagnostics. A ready image alone does not prove successful cleanup. */
export function dependencyCleanupFailure(primary:{error:unknown}|undefined,cleanup:unknown):Error{
  const reason=(primary?String(primary.error)+'; ':'')+'oracle dependency cleanup failed: '+String(cleanup);
  const cause=primary?new AggregateError([primary.error,cleanup],reason):cleanup;
  if(primary?.error instanceof CaseBudgetError)return Object.assign(new CaseBudgetError(reason),{cause});
  if(primary?.error instanceof ToolingInstrumentError)return new ToolingInstrumentError(primary.error.kind,reason,{cause});
  return primary?new AggregateError([primary.error,cleanup],reason):new ToolingInstrumentError('tooling-cleanup',reason,{cause});
}
/** Repository observations have the same revision and literal-path boundary as
 * Git. Package selection remains an answer from the pinned pnpm authority. */
export interface DependencyRepository {
  canonical(source:string):string;
  head(source:string,env:NodeJS.ProcessEnv):string;
  read(source:string,path:string):Buffer;
  exists(source:string,path:string):boolean;
  recipe(source:string):readonly string[];
  tracked(source:string):readonly string[];
  dirty(source:string,paths:readonly string[]):boolean;
  tree(source:string,revision:string,paths?:readonly string[]):string[];
  show(source:string,revision:string,path:string):string;
  manager(source:string):ManagerPin;
  select(capability:DependencyCapability,paths:readonly string[],onCommand:()=>void):Promise<Identity>;
}
const literal=(path:string)=>':(literal)'+path;
const rows=(output:string)=>output.split('\0').filter(Boolean);
const liveRepository:DependencyRepository={
  canonical:realpathSync,
  head:(source,env)=>execFileSync('git',gitArguments(['rev-parse','HEAD']),{cwd:source,env,encoding:'utf8'}).trim(),
  read:(source,path)=>readFileSync(join(source,path)),
  exists:(source,path)=>existsSync(join(source,path)),
  recipe(source){
    // The capability's tree owns its layout, including trees older or newer than this launcher.
    const graph=moduleGraph({sourceRoot:source});
    // Status observations are runtime inputs of the fence, not producer
    // implementation. Keep executable modules and their placed recipe assets;
    // installation metadata and command bytes have their own input identity.
    try{return graph.describe(['tooling/differential/oracle-dependencies.ts']).placingFiles;}
    finally{graph.close();}
  },
  tracked:source=>rows(git(source,'ls-files','-z','--cached')),
  dirty:(source,paths)=>!!git(source,'status','--porcelain','--untracked-files=all','--',...paths.map(literal)),
  tree:(source,revision,paths)=>rows(git(source,'ls-tree','-rz','--full-tree',revision,...(paths?['--',...paths.map(literal)]:[]))),
  show:(source,revision,path)=>git(source,'show',revision+':'+path),
  manager:managerPin,
  async select(capability,paths,onCommand){
    mkdirSync(capability.directory,{recursive:true});
    const selection=mkdtempSync(join(capability.directory,'selection-')),tree=join(selection,'tree'),archive=join(selection,'source.tar');mkdirSync(tree);
    try{
      git(capability.source,'archive','--format=tar','--output='+archive,capability.sourceRevision,'--',...paths.map(literal));
      execFileSync('tar',['-xf',archive,'-C',tree]);rmSync(archive);
      return await withPackageManager(tree,{workers:1},manager=>identity(tree,{pin:manager.pin,run:args=>{onCommand();return manager.run(args);}}));
    }finally{rmSync(selection,{recursive:true,force:true});}
  },
};
function producerIdentity(source:string,repository:DependencyRepository){
  return hash(JSON.stringify(repository.recipe(source).map(file=>[file,hash(repository.read(source,file))])));
}
const helperIdentity=()=>hash(readFileSync(fileURLToPath(import.meta.url)));
export function dependencyCapability(source:string,directory:string,admission:TemporaryAdmissionContext={kind:'standalone'},ownerStep:string|null=null,env:NodeJS.ProcessEnv=process.env,temporary?:{owned:RunTemporary;home:string},repository=liveRepository,helper=helperIdentity):DependencyCapability{
  source=repository.canonical(source);
  // sourceRevision is the committed revision anchor. Only the async install-input
  // projection below determines the source image, never HEAD's whole tree.
  const sourceRevision=repository.head(source,env);
  return {version:1,source,sourceRevision,lockfileSha256:hash(repository.read(source,'pnpm-lock.yaml')),
    helperSha256:helper(),producerSha256:producerIdentity(source,repository),directory:resolve(directory),admission,ownerStep,...(temporary?{temporary}:{})};
}
const liveProtection={inventory:dependencyInventory,links:(path:string)=>lstatSync(path).nlink,chmod:(path:string,mode:number)=>chmodSync(path,mode)};
export function protectDependencyImage(root:string,io:typeof liveProtection=liveProtection):Entry[]{
  const entries=io.inventory(root);
  for(const entry of entries)if(entry.kind==='file'&&io.links(join(root,entry.path))!==1)throw Error('oracle dependency image shares a regular-file inode: '+entry.path);
  for(const entry of entries)if(entry.kind!=='link'){
    entry.mode=dependencyImageMode(entry);
    io.chmod(join(root,entry.path),entry.mode);
  }
  io.chmod(root,0o555);
  return entries;
}
function publish(file:string,value:unknown){const pending=file+'.pending';writeFileSync(pending,JSON.stringify(value,null,2)+'\n',{flag:'wx'});renameSync(pending,file);}
function checked(capability:DependencyCapability,repository=liveRepository,helper=helperIdentity){
  if(capability?.version!==1||!isAbsolute(capability.source)||!isAbsolute(capability.directory)||!capability.directory.includes(sep+'tmp'+sep))throw Error('invalid oracle dependency capability');
  if(capability.admission?.kind!=='gate'&&capability.admission?.kind!=='standalone')throw Error('invalid oracle dependency admission context');
  if(capability.temporary!==undefined&&(!capability.temporary||!capability.temporary.owned||typeof capability.temporary.home!=='string'||!isAbsolute(capability.temporary.home)))throw Error('oracle dependency temporary requires its bound validation home');
  if(capability.ownerStep!==null&&(typeof capability.ownerStep!=='string'||!/^[a-z][a-z0-9-]*$/.test(capability.ownerStep)))throw Error('invalid oracle dependency owner step');
  if(helper()!==capability.helperSha256)throw Error('oracle dependency provisioner source mismatch');
  if(producerIdentity(capability.source,repository)!==capability.producerSha256)throw Error('oracle dependency producer source changed');
  if(hash(repository.read(capability.source,'pnpm-lock.yaml'))!==capability.lockfileSha256)throw Error('oracle dependency lockfile changed: '+capability.source);
}

function cleanInputs(source:string,paths:readonly string[],repository:DependencyRepository){
  const candidates=new Set(installationStatusCandidates(repository.tracked(source),path=>repository.read(source,path).toString('utf8')));
  for(const path of paths)if(!candidates.has(path))throw Error('oracle dependency status input was not in its selection population: '+path);
  if(repository.dirty(source,paths))throw Error('oracle dependency install input is dirty');
}
function selectionRows(capability:DependencyCapability,revision:string,repository:DependencyRepository):string[]{
  const rows=repository.tree(capability.source,revision);
  const names=rows.map(row=>row.slice(row.indexOf('\t')+1)),metadata=names.filter(installationSelectionPath);
  const selected=new Set(installationStatusCandidates(metadata,path=>repository.show(capability.source,revision,path)));
  return rows.filter(row=>selected.has(row.slice(row.indexOf('\t')+1)));
}
function inputRows(capability:DependencyCapability,paths:string[],repository=liveRepository,metadata=selectionRows(capability,capability.sourceRevision,repository)){
  if(JSON.stringify(metadata)!==JSON.stringify(selectionRows(capability,'HEAD',repository)))throw Error('oracle dependency committed install inputs changed: package metadata set');
  cleanInputs(capability.source,paths,repository);
  const rows=(revision:string)=>repository.tree(capability.source,revision,paths);
  const treeRows=rows(capability.sourceRevision);
  if(JSON.stringify(treeRows)!==JSON.stringify(rows('HEAD')))throw Error('oracle dependency committed install inputs changed');
  return treeRows;
}
async function installInputs(capability:DependencyCapability,counts:{pnpmSelectionCommands:number},repository:DependencyRepository,helper:()=>string):Promise<InstallInputs>{
  checked(capability,repository,helper);
  // This small tree supplies committed manifests to the same pnpm authority.
  // It never discovers membership from files that have since been removed.
  const metadata=selectionRows(capability,capability.sourceRevision,repository);
  if(metadata.some(row=>!/^100(?:644|755) blob /.test(row)))throw Error('oracle dependency selection input is not a tracked regular file');
  const selectionPaths=metadata.map(row=>row.slice(row.indexOf('\t')+1));
  inputRows(capability,[...DEPENDENCY_ROOT_INPUTS,...selectionPaths],repository,metadata);
  const selected=await repository.select(capability,selectionPaths,()=>counts.pnpmSelectionCommands++);
  const paths=installationStatusPaths(selected);
  if(paths.some(path=>!path||path==='.'||isAbsolute(path)||!inside(capability.source,resolve(capability.source,path))))throw Error('oracle dependency install input escapes its source');
  const treeRows=inputRows(capability,[...new Set([...paths,...selectionPaths])].sort(),repository,metadata);
  return {version:1,identity:selected,paths,selectionPaths,treeRows,treeSha256:hash(JSON.stringify({paths,selectionPaths,treeRows}))};
}

class ReadyInputMismatch extends Error{}
type DependencyNode={version:string;platform:string;arch:string};
function validateReadyInputs(capability:DependencyCapability,record:InstallInputs,repository:DependencyRepository,node:DependencyNode):void{
  const metadata=selectionRows(capability,capability.sourceRevision,repository),selectionPaths=metadata.map(row=>row.slice(row.indexOf('\t')+1));
  if(record?.version!==1||!Array.isArray(record.paths)||!Array.isArray(record.selectionPaths)||!Array.isArray(record.treeRows)||
     record.paths.some(path=>typeof path!=='string'||!path||path==='.'||isAbsolute(path)||!inside(capability.source,resolve(capability.source,path)))||
     hash(JSON.stringify({paths:record.paths,selectionPaths:record.selectionPaths,treeRows:record.treeRows}))!==record.treeSha256)
    throw Error('oracle dependency recorded install inputs are invalid');
  if(JSON.stringify(record.selectionPaths)!==JSON.stringify(selectionPaths))throw new ReadyInputMismatch('oracle dependency recorded install selection changed');
  if(!record.identity||typeof record.identity!=='object')throw Error('oracle dependency recorded installer identity is missing');
  const {key,...value}=record.identity,pin=repository.manager(capability.source);
  if(value.version!==2||hash(JSON.stringify(value))!==key||!Array.isArray(value.inputs))throw Error('oracle dependency recorded installer identity is invalid');
  if(value.node!==node.version||value.platform!==node.platform||value.arch!==node.arch||value.pnpm!==pin.version||value.manager!=='sha512.'+pin.sha512)throw new ReadyInputMismatch('oracle dependency recorded installer identity changed');
  if(JSON.stringify(inputRows(capability,[...new Set([...record.paths,...selectionPaths])].sort(),repository,metadata))!==JSON.stringify(record.treeRows))throw new ReadyInputMismatch('oracle dependency recorded install input rows changed');
  for(const input of value.inputs){
    if(!record.paths.includes(input.path))throw Error('oracle dependency input is outside its recorded path set');
    const actual=repository.exists(capability.source,input.path)?hash(repository.read(capability.source,input.path)):'absent';
    if(actual!==input.sha256)throw new ReadyInputMismatch('oracle dependency recorded input bytes changed: '+input.path);
  }
}

type BuildResult={run:Awaited<ReturnType<typeof activeCommand>>;args:string[];scope:string;peakBytes:number;cpu:Record<string,number>;oom:number};
type Build = (cap:DependencyCapability,inputSha256:string,env:NodeJS.ProcessEnv,signal:AbortSignal|undefined,accept:(result:BuildResult)=>void)=>Promise<BuildResult>;
type AdmissionResult=Awaited<ReturnType<TemporaryAdmission['acquire']>>;
type CaptureLease=Pick<TemporaryDiskLease,'id'|'pid'|'identity'|'path'|'bytes'|'release'>;
export interface DependencyCaptureIO {
  repository:DependencyRepository;
  helper():string;
  node:DependencyNode;
  host(env:NodeJS.ProcessEnv):HostObservations;
  seal:DependencySealIO;
  wallNow():number;
  read(file:string):Buffer;
  exists(path:string):boolean;
  mkdir(path:string):void;
  publish(path:string,value:unknown):void;
  write(path:string,text:string):void;
  chmod(path:string,mode:number):void;
  inventory(path:string):Entry[];
  packageMetadata(directory:string):ReturnType<typeof capturedPackageMetadata>;
  admission(cap:DependencyCapability,host:HostObservations,env:NodeJS.ProcessEnv):(options:TemporaryWait)=>Promise<{snapshot:AdmissionResult['snapshot'];lease:CaptureLease}>;
  lock(path:string):{close():void}|null;
  pause(signal?:AbortSignal):Promise<unknown>;
  build:Build;
  report(text:string):void;
}
const liveCapture:DependencyCaptureIO={
  repository:liveRepository,helper:helperIdentity,node:{version:process.versions.node,platform:process.platform,arch:process.arch},
  host:hostObservations,seal:liveSealIO,
  wallNow:()=>Date.now(),read:readFileSync,exists:existsSync,mkdir:path=>{mkdirSync(path,{recursive:true});},
  publish,write:writeFileSync,chmod:chmodSync,inventory:dependencyInventory,packageMetadata:capturedPackageMetadata,
  admission(cap,host,env){
    const admission=new TemporaryAdmission({path:cap.directory,context:cap.admission,reservedBytes:CAPTURE_DISK_BYTES,host,env});
    return options=>admission.acquire(options);
  },
  lock:path=>GateResource.tryAcquire(path),
  pause:signal=>pause(100,undefined,{signal}),
  build:runDependencyBuild,
  report:text=>process.stderr.write(text+'\n'),
};
async function runDependencyBuild(capability:DependencyCapability,inputSha256:string,env:NodeJS.ProcessEnv,signal:AbortSignal|undefined,accept:(result:BuildResult)=>void){
  // A gate step uses its reservation. Standalone captures are bounded by
  // their previous captures and the same resident ceiling.
  let reservation:Awaited<ReturnType<typeof reserveJob>>;
  try{reservation=await reserveJob({key:'oracle-dependency-capture',atMostBytes:CAPTURE_BYTES,what:'oracle dependency capture'},{env,signal,report:message=>process.stderr.write(message+'\n')});}
  catch(error){if(signal?.aborted)throw new ToolingInstrumentError('tooling-setup','oracle dependency capture canceled while it waited for memory');throw error;}
  const memory=new MemoryRun({budgetBytes:CAPTURE_BYTES,id:'oracledependency'+process.pid});
  try{
    const worker=memory.worker('build',CAPTURE_BYTES),scope=worker.scope('prlimit',['--core=0','--cpu='+CAPTURE_CPU_SECONDS+':'+(CAPTURE_CPU_SECONDS+1),process.execPath,fileURLToPath(import.meta.url),'--build',JSON.stringify(capability),inputSha256]);
    const run=await activeCommand('systemd-run',scope.argv,{cwd:capability.source,env:{...process.env,...scope.env},cpuBudgetSeconds:CAPTURE_CPU_SECONDS,idleMs:120_000,maxBuffer:32*2**20});
    const peakBytes=Number(readFileSync('/sys/fs/cgroup'+memory.group+'/memory.peak','utf8'));
    const cpu=Object.fromEntries(readFileSync('/sys/fs/cgroup'+memory.group+'/cpu.stat','utf8').trim().split('\n').map(line=>{const [key,value]=line.split(' ');return [key!,Number(value)];}));
    const result={run,args:scope.argv,scope:memory.group,peakBytes,cpu,oom:worker.counters().oom};
    accept(result);return result;
  }finally{try{memory.close();await memory.closed;}finally{if(!reservation.inherited){reservation.release();await reservation.closed;}}}
}

export async function sealDependencyCapability(capability:DependencyCapability,env:NodeJS.ProcessEnv,signal?:AbortSignal,io=liveCapture):Promise<DependencyCapability>{
  signal?.throwIfAborted();
  ownsDependencyRun(capability,env,true);
  const {node}=io;
  if(capability.seal?.nodeVersion===node.version){try{dependencySealReady(capability,env,node.version,io.seal);return capability;}catch(error){throw new ToolingInstrumentError('tooling-setup',String(error));}}
  const {repository}=io;
  const unsealed={...capability};delete unsealed.seal;
  let ready:string|undefined;
  if(unsealed.parentImage){
    const observations=io.host(env),began=observations.now(),parent=unsealed.parentImage;
    const record=dependencyImageReady(parent,node.version,io.seal.inspect);
    if(!record||!parent.seal)throw new ToolingInstrumentError('tooling-setup','parent oracle image is not sealed');
    const bytes=io.read(record),semanticBytes=io.read(join(dirname(record),'semantic.json'));
    if(hash(bytes)!==parent.seal.readySha256||hash(semanticBytes)!==parent.seal.semanticSha256)throw new ToolingInstrumentError('tooling-setup','parent oracle image seal changed: '+record);
    const image:DependencyImage=JSON.parse(bytes.toString()),semantic=JSON.parse(semanticBytes.toString());
    checked(unsealed,repository,io.helper);
    if(image.version!==1||JSON.stringify(image.inputSet)!==JSON.stringify(semantic.inputSet))throw new ToolingInstrumentError('tooling-setup','parent oracle image inputs changed: '+record);
    if(semantic.producerSha256===unsealed.producerSha256&&image.lockfileSha256===unsealed.lockfileSha256){
      try{validateReadyInputs(unsealed,image.inputSet,repository,node);ready=record;}
      catch(error){if(!(error instanceof ReadyInputMismatch))throw error;}
      if(ready){
        // Keep the image in the parent's lifetime; only this handoff's source
        // binding changes after ordinary input validation.
        const ledger=join(unsealed.admission.kind==='gate'?unsealed.admission.temporary.parent:unsealed.directory,'oracle-dependency-calls.jsonl');
        io.mkdir(dirname(ledger));
        const result={...unsealed,directory:parent.directory,seal:{...parent.seal,source:unsealed.source,sourceRevision:unsealed.sourceRevision}};delete result.parentImage;
        io.seal.append(ledger,JSON.stringify({version:1,step:result.ownerStep,nodeVersion:node.version,directory:dirname(ready),mode:'hit',rebound:true,source:result.source,wallMs:observations.now()-began,pnpmSelectionCommands:0})+'\n');
        // Parent sealing already validated and protected the complete tree.
        // Do not chmod its records again: even an unchanged mode changes ctime
        // and would invalidate the parent's still-live immutable-image seal.
        return result;
      }
    }
  }
  ready??=await captureDependencies(unsealed,signal,env,io);
  const image:DependencyImage=JSON.parse(io.read(ready).toString('utf8'));
  const directory=dirname(ready),semanticBytes=io.read(join(directory,'semantic.json')),semantic=JSON.parse(semanticBytes.toString('utf8'));
  const actual=io.inventory(join(directory,'tree'));
  const packageMetadata=dependencyPackageInventory(actual).filter((entry):entry is Extract<Entry,{kind:'file'}>=>entry.kind==='file'&&entry.path.endsWith('/package.json')).map(entry=>({path:entry.path,sha256:entry.sha256,metadata:io.packageMetadata(dirname(join(directory,'tree',entry.path)))}));
  if(JSON.stringify(actual)!==JSON.stringify(image.entries)||hash(JSON.stringify(actual))!==image.treeSha256||
     JSON.stringify(dependencyPackageInventory(actual))!==JSON.stringify(semantic.packages)||JSON.stringify(packageMetadata)!==JSON.stringify(semantic.packageMetadata))throw new ToolingInstrumentError('tooling-setup','oracle dependency image changed before sealing: '+ready);
  io.chmod(join(directory,'semantic.json'),0o444);io.chmod(ready,0o444);
  const seal:DependencyRunSeal={version:2,source:capability.source,sourceRevision:capability.sourceRevision,nodeVersion:node.version,record:ready,readySha256:hash(io.read(ready)),semanticSha256:hash(semanticBytes),identity:dependencySealIdentity(ready,io.seal.inspect)};
  const result={...capability,seal};delete result.parentImage;
  return result;
}
export async function captureDependencies(capability:DependencyCapability,signal?:AbortSignal,env:NodeJS.ProcessEnv=process.env,io=liveCapture):Promise<string>{
  const {node}=io;
  try{const sealed=dependencySealReady(capability,env,node.version,io.seal);if(sealed)return sealed;}catch(error){throw new ToolingInstrumentError('tooling-setup',String(error));}
  const {repository}=io;
  const callStart=io.seal.now();
  const counts={pnpmSelectionCommands:0};
  checked(capability,repository,io.helper);
  const ledger=join(capability.admission.kind==='gate'?capability.admission.temporary.parent:capability.directory,'oracle-dependency-calls.jsonl');
  capability={...capability,directory:join(capability.directory,'node-'+node.version)};
  const admission=io.admission(capability,io.host(env),env);
  io.mkdir(capability.directory);
  const recordCall=(mode:'cold'|'hit'|'held')=>io.seal.append(ledger,JSON.stringify({version:1,step:capability.ownerStep,nodeVersion:node.version,directory:capability.directory,mode,wallMs:io.seal.now()-callStart,...counts})+'\n');
  let lock:ReturnType<DependencyCaptureIO['lock']>;
  while(!(lock=io.lock(join(capability.directory,'build.lock')))){
    if(signal?.aborted)throw Error('oracle dependency capture canceled while waiting');await io.pause(signal);
  }
  try{
    const ready=join(capability.directory,'ready.json'),failed=join(capability.directory,'failed.json'),started=join(capability.directory,'started.json');
    if(signal?.aborted)throw Error('oracle dependency capture canceled before start');
    if(io.exists(failed)){
      const previous=JSON.parse(io.read(failed).toString('utf8')),reason='oracle dependency capture failed: '+previous.reason;
      throw previous.kind==='case-budget'?new CaseBudgetError(reason):new ToolingInstrumentError(previous.kind==='tooling-cleanup'?'tooling-cleanup':'tooling-setup',reason);
    }
    if(io.exists(ready)){
      const image:DependencyImage=JSON.parse(io.read(ready).toString('utf8'));
      const semantic=JSON.parse(io.read(join(capability.directory,'semantic.json')).toString('utf8'));
      if(image.version!==1||image.source!==capability.source||image.lockfileSha256!==capability.lockfileSha256||image.sourceRevision!==capability.sourceRevision||semantic.producerSha256!==capability.producerSha256||JSON.stringify(semantic.inputSet)!==JSON.stringify(image.inputSet))throw Error('oracle dependency ready identity mismatch');
      validateReadyInputs(capability,image.inputSet,repository,node);
      recordCall('hit');
      return ready;
    }
    // A killed builder cannot authorize another acquisition or a fallback.
    if(io.exists(started))throw Error('oracle dependency capture was interrupted: '+started);
    const selectionStart=io.seal.now(),inputSet=await installInputs(capability,counts,repository,io.helper),selectionWallMs=io.seal.now()-selectionStart;
    io.publish(started,{capability,started:new Date(io.wallNow()).toISOString()});
    let diskLease:CaptureLease|null=null,captureFailure:{error:unknown}|undefined;
    try{
      let attempt:Awaited<ReturnType<typeof admission>>;
      try{attempt=await admission({what:'oracle dependency capture',...(signal?{signal}:{})});}
      catch(error){if(signal?.aborted)throw new ToolingInstrumentError('tooling-setup','oracle dependency capture canceled during admission');throw error;}
      diskLease=attempt.lease;
      io.write(join(capability.directory,'admission.json'),JSON.stringify({at:new Date(io.wallNow()).toISOString(),...attempt.snapshot,claim:{id:diskLease.id,pid:diskLease.pid,identity:diskLease.identity,path:diskLease.path,bytes:diskLease.bytes}})+'\n');
      const before=io.seal.now();
      const inputRecord=join(capability.directory,'install-inputs.json');io.publish(inputRecord,inputSet);
      const inputSha256=hash(io.read(inputRecord));
      const {run,peakBytes,cpu}=await io.build(capability,inputSha256,env,signal,result=>{
        const {run,args,scope,peakBytes,cpu,oom}=result;
        const overBudget=oom>0||run.runaway||run.hung||cpu.usage_usec!>CAPTURE_CPU_SECONDS*1e6;
        io.write(join(capability.directory,'command.json'),JSON.stringify({command:'systemd-run',args,scope,peakBytes,residentBudgetBytes:CAPTURE_BYTES,cpuBudgetSeconds:CAPTURE_CPU_SECONDS,...run},null,2)+'\n');
        if(overBudget)throw new CaseBudgetError('oracle dependency capture exceeded its preparation budget: '+(run.runaway??run.hung??'resident memory'));
      });
      io.write(join(capability.directory,'stdout'),run.stdout);io.write(join(capability.directory,'stderr'),run.stderr);
      if(signal?.aborted)throw Error('oracle dependency capture canceled before publication');
      if(run.status!==0||run.signal||run.error||run.hung||run.runaway)throw Error('oracle dependency capture not measured: '+run.out);
      if(JSON.stringify(await installInputs(capability,counts,repository,io.helper))!==JSON.stringify(inputSet))throw Error('oracle dependency install inputs changed during capture');
      const result=JSON.parse(io.read(join(capability.directory,'build-result.json')).toString('utf8')),entries:Entry[]=result.entries;
      if(!Array.isArray(entries)||!Number.isSafeInteger(result.allocatedBytes)||result.allocatedBytes<1||!Number.isFinite(peakBytes)||peakBytes<=0||!Number.isFinite(cpu.user_usec)||!Number.isFinite(cpu.system_usec))throw Error('oracle dependency cost was not measured');
      if(result.allocatedBytes>CAPTURE_DISK_BYTES)throw new CaseBudgetError('oracle dependency capture exceeded its disk reservation: '+result.allocatedBytes+' > '+CAPTURE_DISK_BYTES);
      const image:DependencyImage={version:1,source:capability.source,sourceRevision:capability.sourceRevision,inputSet,lockfileSha256:capability.lockfileSha256,
        treeSha256:hash(JSON.stringify(entries)),manager:repository.manager(capability.source),entries,ownerStep:capability.ownerStep,
        cost:{wallMs:selectionWallMs+io.seal.now()-before,selectionWallMs,userSeconds:cpu.user_usec!/1e6,systemSeconds:cpu.system_usec!/1e6,bytes:entries.reduce((sum,entry)=>sum+(entry.kind==='file'?entry.bytes:0),0),allocatedBytes:result.allocatedBytes,peakBytes,residentBudgetBytes:CAPTURE_BYTES,cpuBudgetSeconds:CAPTURE_CPU_SECONDS,reservedBytes:CAPTURE_DISK_BYTES}};
      if(signal?.aborted)throw Error('oracle dependency capture canceled before publication');
      const packages=dependencyPackageInventory(entries),included=new Set(packages.map(entry=>entry.path));
      const omittedInstallerPaths=entries.filter(entry=>entry.path.split(sep).includes('node_modules')&&!included.has(entry.path)).map(entry=>entry.path);
      const packageMetadata=packages.filter((entry):entry is Extract<Entry,{kind:'file'}>=>entry.kind==='file'&&entry.path.endsWith('/package.json')).map(entry=>({path:entry.path,sha256:entry.sha256,metadata:io.packageMetadata(dirname(join(capability.directory,'tree',entry.path)))}));
      io.publish(join(capability.directory,'semantic.json'),{version:1,inputSet,lockfileSha256:image.lockfileSha256,manager:image.manager,producerSha256:capability.producerSha256,packages,packageMetadata,omittedInstallerPaths});
      io.publish(ready,image);
      io.report('oracle dependency capture: '+JSON.stringify({context:capability.admission.kind,nodeVersion:node.version,...image.cost}));
      recordCall('cold');
      return ready;
    }catch(error){
      captureFailure={error};
      try{io.publish(failed,{kind:error instanceof CaseBudgetError?'case-budget':error instanceof ToolingInstrumentError?error.kind:'tooling-setup',reason:String(error),finished:new Date(io.wallNow()).toISOString()});}
      catch(publicationError){const combined=dependencyCleanupFailure(captureFailure,publicationError);captureFailure={error:combined};throw combined;}
      throw error;
    }finally{
      try{diskLease?.release();}
      catch(cleanup){throw dependencyCleanupFailure(captureFailure,cleanup);}
    }
  }catch(error){recordCall('held');throw error;}finally{lock.close();}
}

async function build(capability:DependencyCapability,inputSha256:string){
  const inputBytes=readFileSync(join(capability.directory,'install-inputs.json'));
  if(hash(inputBytes)!==inputSha256)throw Error('oracle dependency install input record changed');
  const inputSet:InstallInputs=JSON.parse(inputBytes.toString('utf8'));
  checked(capability);
  if(JSON.stringify(inputRows(capability,[...new Set([...inputSet.paths,...inputSet.selectionPaths])].sort()))!==JSON.stringify(inputSet.treeRows))throw Error('oracle dependency install inputs changed before archive');
  const tree=join(capability.directory,'tree'),archive=join(capability.directory,'source.tar');
  if(capability.temporary){
    createRunOracleImage(capability.temporary.owned,capability.temporary.home,tree);
  }else mkdirSync(tree);
  const present=new Set<string>();
  for(const row of inputSet.treeRows)for(let path=row.slice(row.indexOf('\t')+1);path!=='.';path=dirname(path))present.add(path);
  const paths=inputSet.paths.filter(path=>present.has(path));
  git(capability.source,'archive','--format=tar','--output='+archive,capability.sourceRevision,'--',...paths.map(path=>':(literal)'+path));
  execFileSync('tar',['-xf',archive,'-C',tree]);rmSync(archive);
  // The existing offline installer enumerates tracked module paths. A fresh
  // archive has none yet; all workspace importers still come from pnpm itself.
  execFileSync('git',gitArguments(['init','--quiet',tree]));
  const common=resolve(capability.source,git(capability.source,'rev-parse','--git-common-dir')),shared=dirname(common);
  if(await installDependencies(shared,tree,{managerWorkers:1,packageImportMethod:'copy',expectedIdentityKey:inputSet.identity.key})!==inputSet.identity.key)throw Error('oracle dependency installed input identity mismatch');
  rmSync(join(tree,'.git'),{recursive:true});
  if(hash(readFileSync(join(tree,'pnpm-lock.yaml')))!==capability.lockfileSha256)throw Error('oracle dependency installed lockfile mismatch');
  const entries=protectDependencyImage(tree),allocatedBytes=lstatSync(tree).blocks*512+entries.reduce((sum,entry)=>sum+lstatSync(join(tree,entry.path)).blocks*512,0);
  publish(join(capability.directory,'build-result.json'),{entries,allocatedBytes});
}
runAsCommand(import.meta.url,async()=>{
  const controller=new AbortController();
  let operation:Promise<void>|undefined;
  const unregister=registerCommandCloser('oracle dependency operation',{cancel:()=>controller.abort(),close:()=>controller.abort(),closed:async()=>{await operation;}});
  operation=(async()=>{
  try{
    const [mode,raw,inputSha256]=process.argv.slice(2),capability:DependencyCapability=JSON.parse(raw!);
    if(mode==='--build')await build(capability,inputSha256!);
    else if(mode==='--capture')process.stdout.write(await captureDependencies(capability,controller.signal)+'\n');
    else throw Error('unknown oracle dependency operation');
  }catch(error){console.error(String(error));process.exitCode=2;}
  })();
  try{await operation;}finally{unregister();}
});
