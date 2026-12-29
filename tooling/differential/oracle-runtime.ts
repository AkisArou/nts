// Shared child runtime: checked metadata, run seals and Node module hooks.
import {createHash,hash as cryptoHash} from 'node:crypto';
import {openSync,closeSync,readSync,fstatSync,lstatSync,statSync,readFileSync,constants} from 'node:fs';
import {basename,dirname,isAbsolute,join,parse,relative,resolve,sep} from 'node:path';
import {fileURLToPath,pathToFileURL} from 'node:url';
import type {RegisterHooksOptions} from 'node:module';
import type {OracleIdentity,EmitGroup,OwnerImportRoute,OracleRuntimeDescriptor,OracleRuntimeNode,OracleRuntimeRoute} from './oracle-emit.ts';
import type {ToolchainRecords} from './oracle-toolchain.ts';
import {readProcessStat} from './process-stat/main.ts';

// Recipe identity is shared with result-only consumers. It reads pinned source
// bytes and records, never the preparation graph or a compiler API.
const EXECUTION_INPUTS=[
  new URL('./oracle-node-harness.ts',import.meta.url),
  new URL('./oracle-execution.ts',import.meta.url),
  new URL('./oracle-budget.ts',import.meta.url),
  new URL('./oracle-execution-policy.ts',import.meta.url),
  new URL('./oracle-batch.ts',import.meta.url),
  new URL('./file-lock.ts',import.meta.url),
  new URL('./command-entry/main.ts',import.meta.url),
  new URL('./command-entry/instrument.ts',import.meta.url),
  new URL('./command-entry/host-state.ts',import.meta.url),
  new URL('./command-entry/host-state-receipt.ts',import.meta.url),
  new URL('./oracle-seal/main.ts',import.meta.url),
  new URL('./runtime-paths/main.ts',import.meta.url),
  new URL('./process-stat/main.ts',import.meta.url),
] as const;
const RECIPE_INPUTS={
  emitter:new URL('./oracle-emit.ts',import.meta.url),
  services:new URL('./oracle-services.ts',import.meta.url),
  snapshot:new URL('./oracle-snapshot.ts',import.meta.url),
  toolchainCapture:new URL('./oracle-toolchain.ts',import.meta.url),
  loader:new URL('./oracle-loader.ts',import.meta.url),
  filesystem:new URL('./oracle-filesystem.ts',import.meta.url),
  runtime:new URL('./oracle-runtime.ts',import.meta.url),
  resolution:new URL('./oracle-resolution.ts',import.meta.url),
  assets:new URL('./oracle-assets.ts',import.meta.url),
  publisher:new URL('./oracle-result-publisher.ts',import.meta.url),
  runtimeModules:new URL('./oracle-runtime-modules.ts',import.meta.url),
  childBootstrap:new URL('./oracle-child-bootstrap.ts',import.meta.url),
  toolchain:new URL('./oracle-toolchain.json',import.meta.url),
} as const;
const assetName=(input:URL)=>relative(fileURLToPath(new URL('./',import.meta.url)),fileURLToPath(input)).split(sep).join('/');
export const ORACLE_EXECUTION_FILES:readonly string[]=EXECUTION_INPUTS.map(assetName);
/** One declared asset inventory serves recipe hashing and portable bundles. */
export const ORACLE_RUNTIME_FILES:readonly string[]=[...ORACLE_EXECUTION_FILES,...Object.values(RECIPE_INPUTS).map(assetName)];
export const RECIPE_SOURCES=[...ORACLE_RUNTIME_FILES,'oracle-results.ts','oracle-result-bootstrap.ts'];
// The phase a case's oracle stopped in: planning its population, preparing its
// program, or executing it. Only a planned population has a driver.
export type OracleBudget={phase:'plan'|'prepare'|'execute';outcome:'timeout'|'memory-cap';bound:number;signal:string|null;reason:string};
let recipeIdentity:OracleIdentity|undefined;
export function oracleIdentityFor(typescript:OracleIdentity['typescript']):OracleIdentity{
  const dependency=process.env.NTS_ORACLE_DEPENDENCIES?JSON.parse(process.env.NTS_ORACLE_DEPENDENCIES):undefined;
  return recipeIdentity??=captureOracleRecipeIdentity(typescript,readFileSync,dependency);
}
export function captureOracleRecipeIdentity(typescript:OracleIdentity['typescript'],read:(input:URL)=>Buffer,dependency?:{lockfileSha256:string;producerSha256:string}):OracleIdentity{
  const hash=(bytes:string|Uint8Array)=>createHash('sha256').update(bytes).digest('hex');
  return {version:1,typescript,executionSha256:hash(JSON.stringify(EXECUTION_INPUTS.map(input=>hash(read(input))))),
    ...(dependency?{dependencyRecipeSha256:hash(JSON.stringify([dependency.lockfileSha256,dependency.producerSha256]))}:{}),
    emitterSha256:hash(read(RECIPE_INPUTS.emitter)),
    toolchainCaptureSha256:hash(read(RECIPE_INPUTS.toolchainCapture)),
    loaderSha256:hash(read(RECIPE_INPUTS.loader)),
    filesystemSha256:hash(read(RECIPE_INPUTS.filesystem)),
    runtimeSha256:hash(read(RECIPE_INPUTS.runtime)),
    resolutionSha256:hash(read(RECIPE_INPUTS.resolution)),
    assetsSha256:hash(read(RECIPE_INPUTS.assets)),
    publisherSha256:hash(read(RECIPE_INPUTS.publisher)),
    runtimeModulesSha256:hash(read(RECIPE_INPUTS.runtimeModules)),
    childBootstrapSha256:hash(read(RECIPE_INPUTS.childBootstrap)),
    toolchainRecordSha256:hash(read(RECIPE_INPUTS.toolchain)),
    options:JSON.parse(read(RECIPE_INPUTS.toolchain).toString('utf8')).execution.options};
}
export function oracleRecipeIdentity():OracleIdentity{
  const records:{version:number;platforms:Record<string,OracleIdentity['typescript']>;execution:{options:string}}=JSON.parse(readFileSync(RECIPE_INPUTS.toolchain,'utf8'));
  const expected=records.platforms[process.platform+'-'+process.arch];
  if(records.version!==1||!expected)throw Error('oracle TypeScript toolchain has no recorded identity');
  const {version,rootPackageSha256,packageSha256,nativeSha256,nativePackageSha256}=expected;
  return oracleIdentityFor({version,rootPackageSha256,packageSha256,nativeSha256,nativePackageSha256});
}


export type OracleManifest={preloads?:string[];runtimeAssets?:Record<string,string>;runtimeIndex?:OracleSnapshotReference;imports:OwnerImportRoute[];dependencies?:{semanticSha256:string;nodeVersion:string};declarations?:string;observations:HostObservation[];sources:Record<string,string>;version:3;status:'complete';identity:OracleIdentity;project:string|null;entry:string;roots:string[]|null;groups:EmitGroup[];inputs:Record<string,string>;outputs:Record<string,string>};
export type SourceAssetRule={root:string;depth:number;name:string};
/** The most specific declared source prefix selects one exact companion file. */
export function sourceAssetPath(source:string,rules:readonly SourceAssetRule[]):string|null{
  const rule=[...rules].sort((a,b)=>b.root.length-a.root.length).find(rule=>source.startsWith(resolve(rule.root)+sep));
  if(!rule)return null;
  if(!isAbsolute(rule.root)||!Number.isSafeInteger(rule.depth)||rule.depth<0||rule.depth>32||!rule.name||rule.name==='.'||rule.name==='..'||rule.name.includes('/')||rule.name.includes('\\'))throw Error('oracle source asset rule is invalid');
  const parts=relative(rule.root,source).split(sep);
  return parts.length>rule.depth?join(rule.root,...parts.slice(0,rule.depth),rule.name):null;
}

export type CheckerImportRelation={file:string;specifier:string;pos:number;end:number;target:string;sourceSha256:string};
export function checkerImportIdentity(relation:CheckerImportRelation):string{
  return createHash('sha256').update(JSON.stringify([relation.file,relation.specifier,relation.pos,relation.end,relation.target,relation.sourceSha256])).digest('hex');
}
export {dependencyCaptureIdentity,dependencySealIdentity,dependencySealReady,dependencySealError,ownsDependencyRun,DEPENDENCY_SEAL_FIELDS} from './oracle-seal/main.ts';
export type {DependencySealIdentity,DependencyRunSeal} from './oracle-seal/main.ts';

/** A parent-pinned metadata file. Its path is relative to one snapshot. */
export type OracleSnapshotReference=Readonly<{path:string;sha256:string}>;
/** A record moved out of its bucket: its JSON's hash and size, and the content-addressed chunks it is written in, none past the bucket bound. */
export type SnapshotMovedRecord={sha256:string;bytes:number;chunks:{sha256:string;bytes:number}[]};
type SnapshotBucket={version:1;slot:number;entries:([string,unknown]|[string,null,SnapshotMovedRecord])[]};
export type SnapshotSlotIndex={version:2;slots:number;slotBytes:40;table:OracleSnapshotReference;data:OracleSnapshotReference&{bytes:number}};
// Capture descriptor operations and hashing before governed code replaces
// public builtin methods. Every returned value comes from these checked bytes.
const snapshotIO={open:openSync,read:readSync,close:closeSync,stat:fstatSync,kind:lstatSync};
const snapshotCryptoHash=cryptoHash;
export const snapshotHash=(bytes:Buffer|string)=>snapshotCryptoHash('sha256',bytes,'buffer');
export const snapshotSlot=(key:string,slots:number)=>snapshotHash(key).readUInt32LE(0)&(slots-1);
export const SNAPSHOT_SLOT_BYTES=40,MAX_SNAPSHOT_SLOTS=65536,MAX_SNAPSHOT_BUCKET_RECORDS=64,MAX_SNAPSHOT_BUCKET_BYTES=16*2**20;
const snapshotReference=(directory:string,reference:OracleSnapshotReference,extension:'json'|'bin'='json')=>{
  if(!reference||Object.keys(reference).sort().join(',')!=='path,sha256'||
     typeof reference.path!=='string'||typeof reference.sha256!=='string'||
     !/^[a-f0-9]{64}$/.test(reference.sha256)||reference.path!=='runtime-index/'+reference.sha256+'.'+extension)
    throw Error('oracle snapshot metadata reference is invalid');
  const path=resolve(directory,reference.path),part=relative(directory,path);
  if(part==='..'||part.startsWith('..'+sep)||isAbsolute(part))throw Error('oracle snapshot metadata escapes its owner');
  return path;
};
const snapshotRead=(file:string,size?:number,offset=0,expectedSize?:number):Buffer=>{
  const fd=snapshotIO.open(file,constants.O_RDONLY|constants.O_NOFOLLOW);
  try{
    const info=snapshotIO.stat(fd),count=size??info.size;
    if(!info.isFile()||expectedSize!==undefined&&info.size!==expectedSize||!Number.isSafeInteger(count)||count<0||offset<0||offset+count>info.size||count>(size===undefined?65536:MAX_SNAPSHOT_BUCKET_BYTES))throw Error('oracle snapshot metadata size changed: '+file);
    const bytes=Buffer.allocUnsafe(count);let at=0;
    while(at<count){const read=snapshotIO.read(fd,bytes,at,count-at,offset+at);if(!read)throw Error('oracle snapshot metadata read changed: '+file);at+=read;}
    return bytes;
  }finally{snapshotIO.close(fd);}
};
const hex64=(value:unknown):value is string=>typeof value==='string'&&/^[a-f0-9]{64}$/.test(value);
const snapshotSize=(value:unknown,most:number):value is number=>Number.isSafeInteger(value)&&(value as number)>0&&(value as number)<=most;
/** A moved record's row, checked before any of its chunks is opened. */
class SnapshotMoved {
  readonly record:SnapshotMovedRecord;
  constructor(record:SnapshotMovedRecord){
    const keys=(value:object,names:string)=>Object.keys(value).sort().join(',')===names;
    if(typeof record!=='object'||record===null||!keys(record,'bytes,chunks,sha256')||!hex64(record.sha256)||!snapshotSize(record.bytes,Number.MAX_SAFE_INTEGER)
       ||!Array.isArray(record.chunks)||!record.chunks.length
       ||record.chunks.some(chunk=>typeof chunk!=='object'||chunk===null||!keys(chunk,'bytes,sha256')||!hex64(chunk.sha256)||!snapshotSize(chunk.bytes,MAX_SNAPSHOT_BUCKET_BYTES))
       ||record.chunks.reduce((sum,chunk)=>sum+chunk.bytes,0)!==record.bytes)
      throw Error('oracle snapshot metadata moved record is malformed');
    this.record=record;
  }
}
/** One parent-root identity and private checked table per reader. Only the
 * selected bucket is read, and a moved record only when its key is asked
 * for; missing keys never prove filesystem absence. */
export function readOracleSnapshotIndex(directory:string,root:OracleSnapshotReference){
  const directoryInfo=snapshotIO.kind(join(directory,'runtime-index'));
  if(!directoryInfo.isDirectory()||directoryInfo.isSymbolicLink())throw Error('oracle snapshot metadata directory changed');
  const bytes=snapshotRead(snapshotReference(directory,root));
  if(snapshotHash(bytes).toString('hex')!==root.sha256)throw Error('oracle snapshot metadata descriptor changed');
  const descriptor=JSON.parse(bytes.toString('utf8')) as SnapshotSlotIndex;
  if(!descriptor||Object.keys(descriptor).sort().join(',')!=='data,slotBytes,slots,table,version'||descriptor.version!==2||descriptor.slotBytes!==SNAPSHOT_SLOT_BYTES||!Number.isInteger(descriptor.slots)||descriptor.slots<1||descriptor.slots>MAX_SNAPSHOT_SLOTS||(descriptor.slots&(descriptor.slots-1))!==0||!descriptor.data||Object.keys(descriptor.data).sort().join(',')!=='bytes,path,sha256'||!Number.isSafeInteger(descriptor.data.bytes)||descriptor.data.bytes<0||descriptor.data.bytes>=2**32)throw Error('oracle snapshot metadata descriptor is malformed');
  const table=snapshotRead(snapshotReference(directory,descriptor.table,'bin'),descriptor.slots*SNAPSHOT_SLOT_BYTES,0,descriptor.slots*SNAPSHOT_SLOT_BYTES);
  if(snapshotHash(table).toString('hex')!==descriptor.table.sha256)throw Error('oracle snapshot metadata table changed');
  const data=snapshotReference(directory,{path:descriptor.data.path,sha256:descriptor.data.sha256},'bin'),cache=new Map<number,Map<string,unknown>>();
  // Observation only; deterministic guards bind these to actual read/hash sites.
  const cost={descriptorBytes:bytes.length,tableBytes:table.length,bucketBytes:0,bucketReads:0,recordsParsed:0,authenticationHashes:2,movedReads:0,movedBytes:0};
  // Each chunk at its exact recorded size, into one buffer: the record is
  // parsed only once every chunk and then the whole record has been checked.
  const movedValue=({record}:SnapshotMoved):unknown=>{
    const whole=Buffer.allocUnsafe(record.bytes);let at=0;
    for(const chunk of record.chunks){
      const file=snapshotReference(directory,{path:'runtime-index/'+chunk.sha256+'.bin',sha256:chunk.sha256},'bin');
      let fd:number;
      try{fd=snapshotIO.open(file,constants.O_RDONLY|constants.O_NOFOLLOW);}
      catch(error){throw Error('oracle snapshot metadata moved record chunk is missing: '+file,{cause:error});}
      try{
        const info=snapshotIO.stat(fd);if(!info.isFile()||info.size!==chunk.bytes)throw Error('oracle snapshot metadata size changed: '+file);
        for(let done=0;done<chunk.bytes;){const read=snapshotIO.read(fd,whole,at+done,chunk.bytes-done,done);if(!read)throw Error('oracle snapshot metadata read changed: '+file);done+=read;}
      }finally{snapshotIO.close(fd);}
      cost.authenticationHashes++;
      if(snapshotHash(whole.subarray(at,at+chunk.bytes)).toString('hex')!==chunk.sha256)throw Error('oracle snapshot metadata changed: moved record chunk');
      at+=chunk.bytes;
    }
    cost.authenticationHashes++;cost.movedReads++;cost.movedBytes+=record.bytes;
    if(snapshotHash(whole).toString('hex')!==record.sha256)throw Error('oracle snapshot metadata changed: moved record');
    return JSON.parse(whole.toString('utf8'));
  };
  return {get cost(){return Object.freeze({...cost});},get(key:string):unknown{
    if(typeof key!=='string')throw Error('oracle snapshot metadata query key is invalid');
    const slot=snapshotSlot(key,descriptor.slots),previous=cache.get(slot);
    if(previous){
      const value=previous.get(key);if(!(value instanceof SnapshotMoved))return value;
      const read=movedValue(value);previous.set(key,read);return read;
    }
    const offset=table.readUInt32LE(slot*SNAPSHOT_SLOT_BYTES),length=table.readUInt32LE(slot*SNAPSHOT_SLOT_BYTES+4),entries=new Map<string,unknown>();
    if(length){
      if(length>MAX_SNAPSHOT_BUCKET_BYTES||offset+length>descriptor.data.bytes)throw Error('oracle snapshot metadata bucket bounds changed');
      const bytes=snapshotRead(data,length,offset,descriptor.data.bytes);cost.bucketReads++;cost.bucketBytes+=bytes.length;cost.authenticationHashes++;
      if(!snapshotHash(bytes).equals(table.subarray(slot*SNAPSHOT_SLOT_BYTES+8,(slot+1)*SNAPSHOT_SLOT_BYTES)))throw Error('oracle snapshot metadata changed: bucket');
      const record=JSON.parse(bytes.toString('utf8')) as SnapshotBucket;
      if(!record||Object.keys(record).sort().join(',')!=='entries,slot,version'||record.version!==1||record.slot!==slot||!Array.isArray(record.entries)||record.entries.length<1||record.entries.length>MAX_SNAPSHOT_BUCKET_RECORDS)throw Error('oracle snapshot metadata bucket is malformed');
      for(const row of record.entries){
        if(!Array.isArray(row)||!(row.length===2||row.length===3&&row[1]===null)||typeof row[0]!=='string'||entries.has(row[0])||snapshotSlot(row[0],descriptor.slots)!==slot)throw Error('oracle snapshot metadata bucket has invalid or duplicate keys');
        entries.set(row[0],row.length===3?new SnapshotMoved(row[2]):row[1]);cost.recordsParsed++;
      }
    }else if(offset!==0||!table.subarray(slot*SNAPSHOT_SLOT_BYTES+8,(slot+1)*SNAPSHOT_SLOT_BYTES).equals(Buffer.alloc(32)))throw Error('oracle snapshot metadata empty slot is malformed');
    cache.set(slot,entries);
    const value=entries.get(key);if(!(value instanceof SnapshotMoved))return value;
    const read=movedValue(value);entries.set(key,read);return read;
  }};
}

export type NodeResolutionOptions={flags:string[];nodeOptions:string};
export type NodeExecutableIdentity={dev:string;ino:string};
export type NodeResolutionSession={version:1;directory:string;token:string;nodeVersion:string;nodeSha256:string;executable:NodeExecutableIdentity;holder:{pid:number;birth:string};owner:{pid:number;birth:string};options:NodeResolutionOptions;conditions:{esm:string[];cjs:string[]};helperSha256:string};
const executableStat=statSync;
export const nodeExecutableIdentity=(pid:number):NodeExecutableIdentity=>{const info=executableStat('/proc/'+pid+'/exe',{bigint:true});return {dev:String(info.dev),ino:String(info.ino)};};
/** The process stat owner captures its reader at load, before governed code replaces builtins. */
export const nodeProcessBirth=(pid:number)=>{const stat=readProcessStat(pid);if(!stat?.live)throw Error('process is not alive');return String(stat.started);};
export const nodeProcessAlive=(owner:{pid:number;birth:string})=>{try{return nodeProcessBirth(owner.pid)===owner.birth;}catch{return false;}};
/** Mutable resolver state belongs to one run, independently of its reusable image. */
export type NodeResolutionRun={pid:number;birth:string;root:{path:string;dev:number;ino:number;uid:number}};
const resolutionRootStat=lstatSync;
const resolutionHost={
  alive:nodeProcessAlive,uid:()=>process.getuid!(),
  stat:(path:string):Pick<import('node:fs').Stats,'isDirectory'|'isSymbolicLink'|'mode'|'uid'|'dev'|'ino'>=>resolutionRootStat(path),
};
/** The same locator serves preparation and emission; a new temporary in a sealed
 * child does not transfer ownership of its parent's pinned resolver. */
export function nodeResolutionDirectory(owner:NodeResolutionRun|undefined,nodeVersion=process.versions.node,host=resolutionHost):string{
  if(!owner||!Number.isSafeInteger(owner.pid)||owner.pid<=0||typeof owner.birth!=='string'||!host.alive(owner))
    throw Error('oracle resolution run owner is missing or changed');
  const root=owner.root;
  try{
    if(!root||typeof root.path!=='string'||!isAbsolute(root.path)||resolve(root.path)!==root.path||
       ![root.dev,root.ino,root.uid].every(Number.isSafeInteger))throw Error('invalid root');
    const actual=host.stat(root.path);
    if(!actual.isDirectory()||actual.isSymbolicLink()||(actual.mode&0o077)!==0||actual.uid!==host.uid()||
       actual.dev!==root.dev||actual.ino!==root.ino||actual.uid!==root.uid)throw Error('replaced root');
  }catch(error){throw Error('oracle resolution run root changed: '+String(root?.path),{cause:error});}
  if(!/^26\.\d+\.\d+$/.test(nodeVersion))throw Error('oracle resolution Node version is invalid');
  return join(root.path,'node-'+nodeVersion);
}
/** A flag that sets V8's heap limit, as node and V8 spell it, dashes or underscores. */
export const V8_HEAP_FLAG=/^--max[-_](?:old[-_]space[-_]size(?:[-_]percentage)?|semi[-_]space[-_]size|heap[-_]size)(?:=|$)/;
/** What every oracle child's environment adds. Its modules sit in a folder made
 * for the case, and Node keys a compile cache entry by the module's path, so
 * nothing later could read what the child writes. */
export const ORACLE_CHILD_ENVIRONMENT={NODE_DISABLE_COMPILE_CACHE:'1'} as const;
export function nodeResolutionOptions(flags:string[],env:NodeJS.ProcessEnv=process.env,bootstrap?:string,preloads:readonly string[]=[]):NodeResolutionOptions{
  // Keep all execution flags, except the exact owned bootstrap, these
  // presentation/profiling options and the heap bounds, which resolve nothing:
  // every oracle child carries the execution policy's, and a child the program
  // starts itself need not. Unknown options never silently reuse a probe.
  // NODE_OPTIONS remains exact, including its original spelling.
  const execution:string[]=[];
  for(let index=0;index<flags.length;index++){
    const flag=flags[index]!;
    if(flag==='--import'&&(flags[index+1]===bootstrap||preloads.includes(flags[index+1]??''))){index++;continue;}
    // Node's esm/resolve.js applies input-type only to the initial string
    // entry, never imported file URLs. The driver text is not a resolver flag.
    if(['-e','--eval','-p','--print'].includes(flag)){index++;continue;}
    if(flag==='--input-type'){index++;continue;}
    if(flag.startsWith('--input-type='))continue;
    if(flag==='--no-warnings'||flag==='--enable-source-maps'||flag==='--no-enable-source-maps'||flag==='--cpu-prof'||flag==='--heap-prof')continue;
    if(/^--(?:cpu|heap)-prof-(?:dir|name|interval)(?:=|$)/.test(flag)||V8_HEAP_FLAG.test(flag)){if(!flag.includes('='))index++;continue;}
    execution.push(flag);
  }
  return {flags:execution,nodeOptions:env.NODE_OPTIONS??''};
}
export function checkNodeResolutionSession(session:NodeResolutionSession,options:NodeResolutionOptions):void{
  try{
    if(session.version!==1||session.nodeVersion!==process.versions.node||JSON.stringify(session.options)!==JSON.stringify(options))throw Error('oracle resolution options identity changed');
    if(!/^[a-f0-9]{64}$/.test(session.nodeSha256)||!nodeProcessAlive(session.holder)||!nodeProcessAlive(session.owner))throw Error('oracle Node executable holder changed');
    const self=nodeExecutableIdentity(process.pid),holder=nodeExecutableIdentity(session.holder.pid);
    if(self.dev!==session.executable.dev||self.ino!==session.executable.ino||holder.dev!==self.dev||holder.ino!==self.ino)throw Error('oracle Node executable holder changed');
  }catch(error){if(error instanceof Error&&error.message.startsWith('oracle '))throw error;throw Error('oracle Node executable holder changed',{cause:error});}
}

export type ObservationKind='file'|'fileExists'|'directoryExists'|'entries'|'realpath'|'readlink'|'runtimeEntries'|'runtimeKind'|'stat';
export type DirectoryEntries={files:string[];directories:string[]};
export type FileStat={mode:number;size:number;mtimeMs:number};
export type HostObservation={kind:ObservationKind;path:string;value:string|null|boolean|DirectoryEntries|string[]|FileStat};
/** The standalone pinned compiler receives NodeNext's per-file goal through
 * its source extension. Every package candidate uses the caller's captured
 * filesystem; this is compiler resolution, separate from Node host scopes. */
export function oracleTranspileFileName(file:string,module:number|undefined,readFile:(path:string)=>string|null):string{
  if(!module||module<100||module>=200||/\.[cm]ts$/.test(file))return file;
  let goal='commonjs';
  for(let directory=dirname(file);;directory=dirname(directory)){
    const text=readFile(join(directory,'package.json'));
    if(text!==null){goal=(JSON.parse(text) as {type?:unknown}).type==='module'?'module':'commonjs';break;}
    if(directory===dirname(directory))break;
  }
  return file.replace(/\.tsx?$/,goal==='module'?'.mts':'.cts');
}
/** Immutable output namespaces; the construction count is a deterministic cost guard. */
export class OraclePathPrefixes{
  readonly paths:readonly string[];
  readonly constructionMemberships:number;
  private readonly roots:Set<string>;
  private readonly descendants=new Map<string,readonly string[]>();
  constructor(paths:Iterable<string>){
    const all=new Set([...paths].map(path=>resolve(path)));let memberships=0;
    this.paths=Object.freeze([...all].filter(root=>{
      for(let parent=dirname(root);parent!==root;parent=dirname(parent)){
        memberships++;if(all.has(parent))return false;
        if(parent===dirname(parent))break;
      }
      return true;
    }));
    this.roots=new Set(this.paths);
    const descendants=new Map<string,string[]>();
    for(const root of this.paths)for(let parent=root;;parent=dirname(parent)){
      memberships++;
      const children=descendants.get(parent)??[];children.push(root);descendants.set(parent,children);
      if(parent===dirname(parent))break;
    }
    for(const [parent,children] of descendants)this.descendants.set(parent,Object.freeze(children));
    this.constructionMemberships=memberships;
  }
  private covering(path:string,cost?:{memberships:number}):string|undefined{
    for(let parent=resolve(path);;parent=dirname(parent)){
      if(cost)cost.memberships++;
      if(this.roots.has(parent))return parent;
      if(parent===dirname(parent))return undefined;
    }
  }
  has(path:string,cost?:{memberships:number}){return this.covering(path,cost)!==undefined;}
  /** Only namespaces capable of excluding a member of these captured roots. */
  overlapping(paths:Iterable<string>):string[]{
    const result=new Set<string>();
    for(const path of paths){
      const root=resolve(path),ancestor=this.covering(root);
      if(ancestor!==undefined)result.add(ancestor);
      else for(const child of this.descendants.get(root)??[])result.add(child);
    }
    return [...result];
  }
}
export type CapturedModulePath=string&{readonly capturedModulePath:unique symbol};
export type CapturedAlias={path:string;target:string};
/** Canonical module identity through the captured graph, with no host reads. */
export function capturedModuleIdentity(aliases:readonly CapturedAlias[]|((path:string)=>string|undefined)){
  const links=new Map<string,string>(),owners=new Map<string,CapturedModulePath|null>();
  for(const alias of typeof aliases==='function'?[]:aliases){
    if(!alias||Object.keys(alias).sort().join(',')!=='path,target'||!isAbsolute(alias.path)||!isAbsolute(alias.target)||links.has(alias.path))throw Error('invalid oracle captured alias identity');
    links.set(alias.path,alias.target);
  }
  const target=(path:string)=>typeof aliases==='function'?aliases(path):links.get(path);
  const identity=(path:string,active:Set<string>,trace?:Set<string>):CapturedModulePath|null=>{
    if(!isAbsolute(path))throw Error('oracle module identity is not absolute');
    path=resolve(path);const parts:string[]=[];
    for(let part=path;;part=dirname(part)){parts.push(part);if(part===parse(part).root)break;}
    // Follow the first link encountered from the filesystem root, as Node
    // does, rather than looking up an alias spelling as another module.
    const alias=parts.reverse().find(part=>target(part)!==undefined);
    if(!alias)return path as CapturedModulePath;
    if(active.has(alias))return null;
    let owner:CapturedModulePath|null|undefined;
    if(trace){trace.add(alias);owner=identity(target(alias)!,new Set([...active,alias]),trace);}
    else{owner=owners.get(alias);if(owner===undefined){owner=identity(target(alias)!,new Set([...active,alias]));owners.set(alias,owner);}}
    return owner===null?null:identity(resolve(owner,relative(alias,path)),active,trace);
  };
  for(const alias of links.keys())if(!owners.has(alias))owners.set(alias,identity(links.get(alias)!,new Set([alias])));
  const canonical=(path:string)=>identity(path,new Set());
  canonical.trace=(path:string)=>{const aliases=new Set<string>(),owner=identity(path,new Set(),aliases);return {path:owner,aliases:[...aliases]};};
  return canonical;
}
/** Coverage metadata from the unique, already captured package bytes. */
function valid(observation:HostObservation):void{
  if(!observation||typeof observation!=='object'||Object.keys(observation).sort().join(',')!=='kind,path,value'||
     typeof observation.path!=='string'||!isAbsolute(observation.path))throw Error('invalid oracle filesystem observation');
  const value=observation.value;
  switch(observation.kind){
    case 'file':if(value===null||typeof value==='string'&&/^[0-9a-f]{64}$/.test(value))return;break;
    case 'fileExists':case 'directoryExists':if(typeof value==='boolean')return;break;
    case 'realpath':if(typeof value==='string'&&isAbsolute(value))return;break;
    case 'readlink':if(value===null||typeof value==='string')return;break;
    case 'runtimeEntries':if(Array.isArray(value)&&value.every(name=>typeof name==='string'&&!name.includes(sep)&&name!=='.'&&name!=='..'))return;break;
    case 'runtimeKind':if(value===null||['file','directory','symlink','other'].includes(value as string))return;break;
    case 'stat':if(value===null||value&&typeof value==='object'&&!Array.isArray(value)&&'mode' in value&&'size' in value&&'mtimeMs' in value&&
      Object.keys(value).sort().join(',')==='mode,mtimeMs,size'&&Number.isInteger(value.mode)&&value.mode>=0&&value.mode<=0xffffffff&&
      Number.isSafeInteger(value.size)&&value.size>=0&&Number.isInteger(value.mtimeMs)&&Math.abs(value.mtimeMs)<=8_640_000_000_000_000)return;break;
    case 'entries':if(value&&typeof value==='object'&&!Array.isArray(value)&&'files' in value&&'directories' in value&&Object.keys(value).sort().join(',')==='directories,files'&&
      (['files','directories'] as const).every(key=>Array.isArray(value[key])&&value[key].every(name=>typeof name==='string'&&!name.includes(sep)&&name!=='.'&&name!=='..')))return;break;
  }
  throw Error('invalid oracle filesystem '+observation.kind+' observation: '+observation.path);
}
export function sameOracleObservation(a:HostObservation['value'],b:HostObservation['value']){
  if(Array.isArray(a)||Array.isArray(b))return Array.isArray(a)&&Array.isArray(b)&&JSON.stringify(a)===JSON.stringify(b);
  if(a&&b&&typeof a==='object'&&typeof b==='object'){
    if('mode' in a||'mode' in b)return 'mode' in a&&'mode' in b&&a.mode===b.mode&&a.size===b.size&&a.mtimeMs===b.mtimeMs;
    return 'files' in a&&'files' in b&&JSON.stringify([a.files,a.directories])===JSON.stringify([b.files,b.directories]);
  }
  return a===b;
}
/** The child runtime's monotonic clock for observation telemetry. */
export function oracleRuntimeNow():number{return performance.now();}
export function validateRuntimeObservations(observations:HostObservation[],read:(kind:ObservationKind,path:string)=>HostObservation['value'],now=oracleRuntimeNow):{count:number;wallMs:number}{
  const start=now();
  if(!Array.isArray(observations))throw Error('oracle filesystem observations are missing');
  for(const observation of observations){
    valid(observation);
    if(!sameOracleObservation(observation.value,read(observation.kind,observation.path)))
      throw Error(`oracle filesystem ${observation.kind} changed: ${observation.path}`);
  }
  return {count:observations.length,wallMs:now()-start};
}

export type ResolutionPackageFact={directory:string;valid:boolean;main:string|null;name:string|null;exports:unknown};
/** Candidate suffixes from Node's legacyMainResolve; all selection stays in Node. */
export const ORACLE_NODE_RESOLUTION_RECIPE=Object.freeze({version:1,nodeMajors:Object.freeze([26]),extensions:Object.freeze(['.js','.json','.node']),
  mainSuffixes:Object.freeze(['','.js','.json','.node','/index.js','/index.json','/index.node']),
  packageIndexSuffixes:Object.freeze(['/index.js','/index.json','/index.node'])});
/** Query order only, from the versioned Node recipe. Consumers retain the
 * first package answer and stop there; Bun does not inherit this protocol. */
export function* oracleNodePackageScopes(file:string):Generator<string>{
  for(let directory=dirname(file);;directory=dirname(directory)){
    if(directory.split(sep).at(-1)==='node_modules')return;
    yield join(directory,'package.json');
    if(directory===dirname(directory))return;
  }
}
export function oracleLegacyMainQueries(directory:string,main:string|null):string[]{
  return [...(main?ORACLE_NODE_RESOLUTION_RECIPE.mainSuffixes.map(suffix=>resolve(directory,main+suffix)):[]),
    ...ORACLE_NODE_RESOLUTION_RECIPE.packageIndexSuffixes.map(suffix=>resolve(directory,'.'+suffix))];
}
export type ResolutionDomainRecord={recipe:typeof ORACLE_NODE_RESOLUTION_RECIPE;roots:string[];excluded:string[];aliases:CapturedAlias[];files:string[];directories:string[];absent:string[];scopeAbsent:string[];moduleAbsent:string[];packages:ResolutionPackageFact[]};
export type SparseResolutionDomainRecord={recipe:typeof ORACLE_NODE_RESOLUTION_RECIPE;roots:string[];excluded:string[]|Pick<OraclePathPrefixes,'has'>;aliases:(path:string)=>string|undefined;lookup:(path:string)=>{kind:string|null;absent?:boolean;scopeAbsent?:boolean;moduleAbsent?:boolean;package?:Omit<ResolutionPackageFact,'directory'>}|undefined};
export type ResolutionQuery={kind:'file'|'package'|'node_modules';path:string};
export type ResolutionProof={complete:boolean;queries:ResolutionQuery[];reason?:string};
const intrinsicFileURLToPath=fileURLToPath,IntrinsicURL=URL;
/** Node's ESM finalizeResolution validates the file URL before its first
 * filesystem query. This proves only that Node will reject it, never absence. */
export function oracleFileUrlErrorProof(request:{nodeMajor:number;mode:'esm'|'cjs';specifier:string}):ResolutionProof|undefined{
  if(request.mode!=='esm'||!ORACLE_NODE_RESOLUTION_RECIPE.nodeMajors.includes(request.nodeMajor)||!/^file:/i.test(request.specifier))return;
  try{
    const url=new IntrinsicURL(request.specifier);
    if(url.protocol!=='file:')return;
    intrinsicFileURLToPath(url);
  }catch(error){
    if(error&&typeof error==='object'&&'code' in error&&(error.code==='ERR_INVALID_FILE_URL_HOST'||error.code==='ERR_INVALID_FILE_URL_PATH'))return {complete:true,queries:[]};
  }
  return;
}
/** One immutable data authority. It enumerates queries, never a selected file. */
export class OracleResolutionDomain{
  private readonly identity:ReturnType<typeof capturedModuleIdentity>;
  private readonly roots:OraclePathPrefixes;
  private readonly excluded:Pick<OraclePathPrefixes,'has'>;
  private readonly files:Pick<Set<string>,'has'>;
  private readonly directories:Pick<Set<string>,'has'>;
  private readonly absent:Pick<Set<string>,'has'>;
  private readonly scopeAbsent:Pick<Set<string>,'has'>;
  private readonly moduleAbsent:Pick<Set<string>,'has'>;
  private readonly packages:Pick<Map<string,ResolutionPackageFact>,'get'>;
  constructor(record:ResolutionDomainRecord|SparseResolutionDomainRecord){
    if(JSON.stringify(record.recipe)!==JSON.stringify(ORACLE_NODE_RESOLUTION_RECIPE))throw Error('oracle resolution recipe is unsupported');
    this.identity=capturedModuleIdentity(record.aliases);
    const owner=(path:string)=>{const key=this.identity(path);if(key===null)throw Error('oracle cyclic resolution identity: '+path);return key;};
    const keys=(paths:string[])=>new Set(paths.map(owner));
    this.roots=new OraclePathPrefixes(record.roots.map(owner));this.excluded=Array.isArray(record.excluded)?new OraclePathPrefixes(record.excluded.map(owner)):record.excluded;
    if('lookup' in record){
      this.files={has:path=>record.lookup(path)?.kind==='file'};
      this.directories={has:path=>record.lookup(path)?.kind==='directory'};
      this.absent={has:path=>record.lookup(path)?.absent===true};
      this.scopeAbsent={has:path=>record.lookup(path)?.scopeAbsent===true};
      this.moduleAbsent={has:path=>record.lookup(path)?.moduleAbsent===true};
      this.packages={get:path=>{const fact=record.lookup(join(path,'package.json'))?.package;return fact?{directory:path,...fact}:undefined;}};
      return;
    }
    this.files=keys(record.files);this.directories=keys(record.directories);this.absent=keys(record.absent);this.scopeAbsent=keys(record.scopeAbsent);this.moduleAbsent=keys(record.moduleAbsent);
    const packages=new Map<string,ResolutionPackageFact>();this.packages=packages;
    for(const fact of record.packages){
      const key=owner(fact.directory),value={...structuredClone(fact),directory:key},previous=this.packages.get(key);
      if(previous&&JSON.stringify(previous)!==JSON.stringify(value))throw Error('conflicting oracle package facts: '+key);
      packages.set(key,value);
    }
  }
  /** Exact file membership in the same finite namespace used by resolution. */
  queryFile(path:string):ResolutionProof&{file?:boolean}{
    const key=this.identity(path),complete=key!==null&&!this.excluded.has(key)&&
      (this.files.has(key)||this.directories.has(key)||this.absent.has(key)||this.roots.has(key));
    return {complete,queries:[{kind:'file',path}],...(complete?{file:this.files.has(key!)}:{reason:'unobserved captured file: '+path})};
  }
  prove(request:{nodeMajor:number;mode:'esm'|'cjs';specifier:string;parent:string;direct?:string;extensions?:readonly string[]}):ResolutionProof{
    const queries:ResolutionQuery[]=[],seen=new Set<string>();let reason:string|undefined;
    if(!ORACLE_NODE_RESOLUTION_RECIPE.nodeMajors.includes(request.nodeMajor))return {complete:false,queries,reason:'unsupported Node resolution recipe'};
    const rejected=oracleFileUrlErrorProof(request);if(rejected)return rejected;
    if(request.mode==='cjs'&&JSON.stringify(request.extensions)!==JSON.stringify(ORACLE_NODE_RESOLUTION_RECIPE.extensions))return {complete:false,queries,reason:'unproved CommonJS extension registry'};
    const fail=(message:string)=>{reason??=message;return false;};
    const own=(path:string)=>this.identity(path);
    const complete=(path:string)=>{const key=own(path);return key!==null&&(this.files.has(key)||this.roots.has(key))&&!this.excluded.has(key);};
    const query=(kind:ResolutionQuery['kind'],path:string)=>{const key=kind+'\0'+path;if(!seen.has(key)){seen.add(key);queries.push({kind,path});}};
    const scopes=(file:string):{complete:boolean;fact?:ResolutionPackageFact}=>{
      for(const path of oracleNodePackageScopes(file)){
        const directory=dirname(path),key=own(path);query('package',path);
        if(key===null)return {complete:fail('cyclic package scope')};
        const fact=this.packages.get(own(directory)!);
        if(fact)return {complete:true,fact};
        if(this.files.has(key))return {complete:fail('missing package facts for captured metadata: '+path)};
        if(!this.scopeAbsent.has(key)&&!complete(path))return {complete:fail('unobserved package scope: '+path)};
      }
      return {complete:true};
    };
    const candidate=(path:string)=>{
      query('file',path);const key=own(path);
      if(key===null||!complete(path))return fail('incomplete module candidate: '+path);
      return !this.files.has(key)||scopes(path).complete&&scopes(key).complete;
    };
    const direct=(path:string)=>{
      query('file',path);const key=own(path);
      if(key===null)return fail('cyclic direct module');
      // A runtime-rewritten TS route is not an observed missing JS module.
      if(!this.files.has(key)&&!this.directories.has(key)&&!this.absent.has(key))return fail('unprepared direct module request: '+path);
      // An exact observed absence suffices for ESM's direct file lookup.
      if(!complete(path)&&(!this.absent.has(key)||this.excluded.has(key)))return fail('incomplete direct module domain: '+path);
      return !this.files.has(key)||scopes(path).complete&&scopes(key).complete;
    };
    // Node26 legacyMainResolve: main itself, three extensions, three
    // main/index variants, then three package/index fallbacks. No selection.

    const metadata=(directory:string)=>{
      const path=join(directory,'package.json'),key=own(directory);query('package',path);
      return key===null?undefined:this.packages.get(key);
    };
    const exportTargets=(directory:string,value:unknown):boolean=>{
      if(value===null)return true;
      if(typeof value==='string'){
        if(!value.startsWith('./')||value.includes('*')||value.includes('%')||value.includes('\\'))return fail('unproved package export target');
        return candidate(resolve(directory,value));
      }
      if(Array.isArray(value))return value.every(item=>exportTargets(directory,item));
      if(value&&typeof value==='object'){
        if(Object.keys(value).some(key=>key.includes('*')))return fail('unproved package export pattern');
        return Object.values(value).every(item=>exportTargets(directory,item));
      }
      return fail('unproved package exports shape');
    };
    const packageDomain=(directory:string,subpath:string,mode:'esm'|'cjs'='esm'):boolean=>{
      const fact=metadata(directory);
      if(!candidate(join(directory,'package.json')))return false;
      if(fact&&!fact.valid)return true; // Node owns the original parse error.
      if(mode==='esm'&&fact?.exports!=null)return exportTargets(directory,fact.exports);
      if(subpath)return candidate(resolve(directory,subpath));
      return oracleLegacyMainQueries(directory,fact?.main??null).every(candidate);
    };
    if(request.mode==='cjs'){
      if(!isAbsolute(request.specifier)||!request.direct||!isAbsolute(request.direct))fail('unproved CommonJS route');
      else {
        if([request.direct,...ORACLE_NODE_RESOLUTION_RECIPE.extensions.map(ext=>request.direct+ext)].every(candidate)){
          const key=own(request.direct);
          if(key!==null&&this.directories.has(key))packageDomain(request.direct,'','cjs');
        }
      }
    }else if(request.direct)direct(request.direct);
    else {
      const specifier=request.specifier;
      if(specifier.startsWith('#')||specifier.includes('%')||specifier.includes('\\')||specifier.split('/').some(part=>part==='.'||part==='..'))fail('unproved ESM request kind');
      else {
        const parts=specifier.split('/'),count=specifier.startsWith('@')?2:1,name=parts.slice(0,count).join('/'),subpath=parts.slice(count).join('/');
        if(!name||count===2&&parts.length<2||parts.some(part=>!part)||name.startsWith('.')||name.includes(':'))fail('unproved ESM package name');
        else {
          const scope=scopes(request.parent);
          if(!scope.complete)return {complete:false,queries,reason};
          const self=scope.fact;
          if(self&&!self.valid)return {complete:true,queries};
          if(self?.name===name&&self.exports!=null)packageDomain(self.directory,subpath);
          else {
            
            for(let directory=dirname(request.parent);;directory=dirname(directory)){
              const modules=join(directory,'node_modules'),target=join(modules,name),key=own(target),moduleKey=own(modules);query('node_modules',target);
              if(key!==null&&this.directories.has(key)){packageDomain(target,subpath);break;}
              if(moduleKey===null||!this.moduleAbsent.has(moduleKey)&&!complete(target)){fail('unobserved node_modules query: '+target);break;}
              if(directory===dirname(directory))break;
            }
            // If every ancestor lookup through filesystem root was observed
            // missing, Node owns the ordinary package-not-found exception.
          }
        }
      }
    }
    return {complete:reason===undefined,queries,...(reason?{reason}:{})};
  }
}


export interface RuntimeQueryInputs{
  runtimeRoots:readonly string[];
  identity:ReturnType<typeof capturedModuleIdentity>;
  runtimeKinds:{get(path:string):string|null|undefined};
  runtimeLinks:{get(path:string):string|undefined};
  runtimeHashes:{get(path:string):string|undefined};
}
export function oracleRuntimeQueryFacts({runtimeRoots,identity,runtimeKinds,runtimeLinks,runtimeHashes}:RuntimeQueryInputs,queries:readonly {path:string}[],assetBytes=false):HostObservation[]{
  const facts=new Map<string,HostObservation>();
  const put=(kind:HostObservation['kind'],path:string,value:HostObservation['value'])=>{
    const key=kind+'\0'+path,previous=facts.get(key);
    if(previous&&JSON.stringify(previous.value)!==JSON.stringify(value))throw Error('conflicting oracle runtime query facts: '+path);
    facts.set(key,{kind,path,value});
  };
  const prefixes=(file:string)=>{
    const root=runtimeRoots.filter(root=>file===root||file.startsWith(root+sep)).sort((a,b)=>b.length-a.length)[0];
    if(!root)throw Error('oracle runtime query leaves owned namespace: '+file);
    const parts=relative(root,file).split(sep).filter(Boolean);let current=root;
    for(let index=0;index<=parts.length;index++){
      const kind=runtimeKinds.get(current)??null;put('runtimeKind',current,kind);
      if(kind==='symlink'){
        const text=runtimeLinks.get(current);if(text===undefined)throw Error('oracle runtime link has no recorded text: '+current);
        put('readlink',current,text);break;
      }
      if(kind!=='directory'||index===parts.length)break;
      current=join(current,parts[index]!);
    }
  };
  for(const query of queries){
    const trace=identity.trace(query.path);
    prefixes(query.path);for(const alias of trace.aliases)prefixes(alias);
    // A complete captured cycle has no final file. Validate every traversed
    // link, then let Node produce its ordinary ELOOP for this filesystem use.
    if(trace.path===null)continue;
    prefixes(trace.path);
    // Candidate module bytes do not select a path. Node's package metadata
    // does; executable bytes are checked once at the load-result boundary.
    if(runtimeKinds.get(trace.path)==='file'&&(assetBytes||basename(trace.path)==='package.json')){
      const expected=runtimeHashes.get(trace.path);if(!expected)throw Error('oracle runtime query file has no byte owner: '+trace.path);
      put('file',trace.path,expected);
    }
  }
  return [...facts.values()];
}

type RuntimeHookRoute=Pick<OracleRuntimeRoute,'source'|'execution'|'map'>;
type RuntimeHookTree={root:string;identity:(path:string)=>string|null};
type RuntimeRouteLookup={get(path:string):RuntimeHookRoute|undefined;has(path:string):boolean};

export function oracleBootstrapURL(value:URL|string,files:ReadonlyMap<string,string>,read:(file:string)=>Buffer,instrument:(error:unknown)=>never):string|undefined{
  const url=typeof value==='string'?new URL(value):value;
  if(url.protocol!=='file:'||url.search||url.hash)return;
  const file=fileURLToPath(url),expected=files.get(file);
  if(!expected)return;
  if(snapshotHash(read(file)).toString('hex')!==expected)return instrument(Error('oracle bootstrap asset changed: '+file));
  const compiled=file.replace(/\.(?:m?ts|m?js)$/,'.mjs');
  return pathToFileURL(files.has(compiled)?compiled:file).href;
}

export function assertOracleBootstrapIdentity(identity:OracleIdentity,records:ToolchainRecords,platform:string,read:(file:string)=>Buffer):void{
  const expected=records.platforms[platform],hashFile=(file:string)=>snapshotHash(read(file)).toString('hex');
  if(!identity||identity.version!==1||identity.options!==records.execution.options||!expected||
     (['version','rootPackageSha256','packageSha256','nativeSha256','nativePackageSha256'] as const).some(key=>identity.typescript?.[key]!==expected[key])||
     identity.resolutionSha256!==hashFile('oracle-resolution.ts')||identity.runtimeSha256!==hashFile('oracle-runtime.ts')||
     identity.assetsSha256!==hashFile('oracle-assets.ts')||identity.filesystemSha256!==hashFile('oracle-filesystem.ts')||
     identity.emitterSha256!==hashFile('oracle-emit.ts')||identity.loaderSha256!==hashFile('oracle-loader.ts')||
     identity.publisherSha256!==hashFile('oracle-result-publisher.ts')||identity.toolchainCaptureSha256!==hashFile('oracle-toolchain.ts')||
     identity.runtimeModulesSha256!==hashFile('oracle-runtime-modules.ts')||identity.childBootstrapSha256!==hashFile('oracle-child-bootstrap.ts')||
     identity.toolchainRecordSha256!==hashFile('oracle-toolchain.json'))throw Error('oracle TypeScript emit identity mismatch or incomplete preparation');
  if(snapshotHash(Buffer.from(JSON.stringify(ORACLE_EXECUTION_FILES.map(hashFile)))).toString('hex')!==identity.executionSha256)
    throw Error('oracle execution source identity changed');
}

export function oracleExecutionDriver(record:unknown,manifestSha256:string,read:(file:string)=>Buffer,realpath:(file:string)=>string):{path:string;sha256:string}{
  const value=record as {version?:unknown;manifestSha256?:unknown;driver?:{path:string;sha256:string}}|null;
  if(!value||value.version!==1||Object.keys(value).length!==3||value.manifestSha256!==manifestSha256||!value.driver||Object.keys(value.driver).length!==2||
     typeof value.driver.path!=='string'||!isAbsolute(value.driver.path)||realpath(value.driver.path)!==value.driver.path||
     typeof value.driver.sha256!=='string'||!/^[a-f0-9]{64}$/.test(value.driver.sha256))throw Error('oracle execution module input identity mismatch');
  if(snapshotHash(read(value.driver.path)).toString('hex')!==value.driver.sha256)throw Error('oracle execution driver changed: '+value.driver.path);
  return value.driver;
}

type RuntimeOwner={project:string;output:string};
export type CapturedRuntimeRoute=Omit<OracleRuntimeRoute,'group'|'output'|'execution'>&{group:RuntimeOwner;output:string;execution:string};
export function checkedOracleRuntimeSourceRoutes(source:string,values:OracleRuntimeRoute[]|undefined,observed:{
  owner(key:string):RuntimeOwner;
  route(file:string):string;
  treeFor(file:string):unknown;
  input(path:string):unknown;
  node(path:string):OracleRuntimeNode|undefined;
  hash(path:string):string|undefined;
},instrument:(error:unknown)=>never):CapturedRuntimeRoute[]|undefined{
  if(values!==undefined&&!Array.isArray(values))return instrument(Error('oracle snapshot source routes are invalid'));
  return values?.map(value=>{
    const project=observed.owner(value.group),output=observed.route(value.output),execution=observed.route(value.execution);
    if(value.source!==source||project.project!==value.project||!output.startsWith(project.output+sep)||!observed.treeFor(execution)||observed.input(source)!==value.sourceSha256||observed.node(output)?.compiled?.source!==source||observed.node(execution)?.compiled?.source!==source||observed.hash(output)!==observed.hash(execution)||!observed.hash(output))
      return instrument(Error('oracle snapshot source route has no exact owner: '+source));
    return {...value,group:project,output,execution};
  });
}

type PlainNodeQualification={
  captured(path:string):string|undefined;
  governed(path:string):boolean;
  originalHash(path:string):string|undefined;
  runtimeHash(path:string):string|undefined;
};
export function oraclePlainNodeInputs(record:unknown,manifestSha256:string,observed:PlainNodeQualification):Set<string>{
  const value=record as {version?:unknown;manifestSha256?:unknown;inputs?:{path:string;sha256:string}[]}|null;
  if(!value||value.version!==1||Object.keys(value).sort().join(',')!=='inputs,manifestSha256,version'||value.manifestSha256!==manifestSha256||!Array.isArray(value.inputs))throw Error('oracle plain Node input identity mismatch');
  const authored=new Set<string>();
  for(const input of value.inputs){
    const captured=typeof input?.path==='string'?observed.captured(input.path):undefined;
    if(!input||Object.keys(input).sort().join(',')!=='path,sha256'||!isAbsolute(input.path)||!captured||observed.governed(input.path)||
       authored.has(input.path)||observed.originalHash(input.path)!==input.sha256||observed.runtimeHash(captured)!==input.sha256)
      throw Error('oracle plain Node input has no matching captured original: '+String(input?.path));
    authored.add(input.path);
  }
  return authored;
}

export function qualifiesAuthoredCommonJS(source:string,parent:string|undefined,inputs:{governed:(source:string)=>boolean;captured:(source:string)=>boolean;authored:ReadonlySet<string>;plainParents:ReadonlySet<string>}):boolean{
  return !inputs.governed(source)&&inputs.captured(source)&&(inputs.authored.has(source)||!!parent&&inputs.plainParents.has(pathToFileURL(parent).href));
}

export function oracleHarnessConsumer<T>(eligible:()=>boolean,grant:()=>T,instrument:(error:unknown)=>never):()=>T{
  let issued=false;
  return ()=>{
    if(issued||!eligible())return instrument(Error('oracle harness capability is unavailable or already consumed'));
    issued=true;return grant();
  };
}

export function oracleModuleProducerSource(url:string,lookup:(file:string)=>{source:string}|undefined):string|null{
  return url.startsWith('file:')?lookup(fileURLToPath(url))?.source??null:null;
}

export function verifiedOwnerImportRoutes(source:string,records:readonly (OwnerImportRoute&{relation:CheckerImportRelation})[],
  owned:(route:OwnerImportRoute)=>boolean,sourceHash:()=>string|undefined,instrument:(error:unknown)=>never):Map<string,OwnerImportRoute>{
  const routes=new Map<string,OwnerImportRoute>();
  for(const item of records){
    const relation=item.relation,selected=owned(item);
    if(!relation||checkerImportIdentity(relation)!==item.relationSha256||relation.file!==source||relation.specifier!==item.specifier||relation.target!==item.target||sourceHash()!==relation.sourceSha256||!selected)return instrument(Error('oracle checker import relation differs from its owner route: '+item.specifier));
    const same=routes.get(item.specifier);
    if(same&&(same.target!==item.target||same.project!==item.project||same.execution!==item.execution))return instrument(Error('oracle owner import route is ambiguous: '+item.specifier));
    routes.set(item.specifier,item);
  }
  return routes;
}

export function oracleCapturedRuntimeFile(source:string,roots:readonly string[],query:(root:string,path:string)=>ResolutionProof&{file?:boolean},
  asset:(source:string)=>string|undefined,verify:(root:string,queries:ResolutionQuery[])=>void):string|null{
  const plans=roots.map(root=>({root,proof:query(root,join(root,relative(parse(source).root,source)))})).filter(item=>item.proof.complete);
  if(!plans.length||plans.some(item=>item.proof.file!==plans[0]!.proof.file))throw Error('oracle captured asset query was not observed: '+source);
  const file=asset(source);
  if(plans[0]!.proof.file&&!file)throw Error('oracle captured asset query has no published file: '+source);
  for(const {root,proof} of plans)verify(root,proof.queries);
  return plans[0]!.proof.file?file!:null;
}

/** Snapshot facts and Node's public hooks are separate inputs. The runtime
 * bootstrap authenticates the former and supplies live checks for each query. */
export interface OracleHookInputs{
  descriptor:Pick<OracleRuntimeDescriptor,'entry'|'resolution'>;
  index:{get(key:string):unknown};
  trees:ReadonlyMap<string,RuntimeHookTree>;
  treeFor(file:string):RuntimeHookTree|undefined;
  sources:{get(file:string):RuntimeHookRoute[]|undefined;has(file:string):boolean};
  executions:RuntimeRouteLookup;
  outputOwners:RuntimeRouteLookup;
  ownerImports:{get(source:string):ReadonlyMap<string,OwnerImportRoute>|undefined};
  assetsBySource:{get(source:string):string|undefined};
  runtimeHashes:{get(file:string):string|undefined};
  bootstrapFiles:ReadonlyMap<string,string>;
  bootstrapURL:string;
  bootstrap(value:URL|string):string|undefined;
  plainParents:ReadonlySet<string>;
  plainLoads:Set<string>;
  authoredInputs:ReadonlySet<string>;
  governedOriginals:Map<string,string>;
  dependencyRoot:string|undefined;
  dependencySource:string|undefined;
  dependencyFiles:{has(file:string):boolean};
  executionDriver:{path:string;sha256:string}|undefined;
  domainProofs:{get(root:string):OracleResolutionDomain['prove']};
  runtimeQueryFacts(root:string,queries:ResolutionQuery[]):HostObservation[];
  replayRuntime(kind:ObservationKind,file:string):HostObservation['value'];
  read(file:string):Buffer;
  pathPresent(file:string):boolean;
  now():number;
  extensionRegistry(cjs:boolean):{keys:string[];matches:boolean};
  inputType():boolean|undefined;
  builtin(specifier:string):boolean;
  nodeMajor:number;
  liveResolution():void;
  route(file:string):string;
  compiled(file:string):RuntimeHookRoute|undefined;
  publishedExecution(source:string):string;
  plainReceipt(file:string):void;
  instrument(error:unknown):never;
}

export function oracleModuleHooks(inputs:OracleHookInputs):Required<RegisterHooksOptions>{
  const {descriptor,index,trees,treeFor,sources,executions,outputOwners,ownerImports,assetsBySource,runtimeHashes,bootstrapFiles,
    bootstrapURL,bootstrap,plainParents,plainLoads,authoredInputs,governedOriginals,dependencyRoot,dependencySource,dependencyFiles,
    executionDriver,domainProofs,runtimeQueryFacts,replayRuntime,read,pathPresent,now,extensionRegistry,inputType,builtin,nodeMajor,
    liveResolution,route,compiled,publishedExecution,plainReceipt,instrument}=inputs;
  const hashBytes=(bytes:Buffer)=>snapshotHash(bytes).toString('hex');
  return {
    resolve(specifier,context,next){
      const unprepared=(reason:string):never=>instrument(Error(reason));
      // Node's synchronous CJS resolver takes filesystem paths; its ESM resolver
      // takes URLs. This changes only the handoff spelling, never the format.
      const resolveFile=(url:URL)=>next(context.conditions.includes('require')?fileURLToPath(url)+url.search+url.hash:url.href,context);
      const sourceOf=(url:URL)=>{
        const file=fileURLToPath(url),selected=executions.get(file)??outputOwners.get(file),tree=treeFor(file);
        let original=selected?.source??(tree?resolve(parse(descriptor.entry).root,relative(tree.root,file)):file);
        if(dependencyRoot&&original.startsWith(dependencyRoot+sep))original=join(dependencySource!,relative(dependencyRoot,original));
        return original;
      };
      const canonical=(result:ReturnType<typeof next>)=>{
        if(!result.url.startsWith('file:'))return result;
        const url=new URL(result.url),original=sourceOf(url);
        let target:string|undefined;
        if(/\.[cm]?tsx?$/.test(url.pathname)){
          const owners=new Set([...trees.values()].map(tree=>tree.identity(original)).filter(file=>file!==null&&sources.has(file)));
          const source=sources.has(original)?original:owners.size===1?[...owners][0]!:undefined;
          const selected=source&&sources.get(source);
          if(!selected)return unprepared('oracle TypeScript import was not prepared: '+original);
          target=publishedExecution(source!);
        }else{
          const selected=executions.get(fileURLToPath(url));
          // Raw assets already in an owned tree keep Node's own context. An
          // application copy must not jump into a different project's view.
          const owned=treeFor(fileURLToPath(url))&&runtimeHashes.get(fileURLToPath(url));
          target=selected?publishedExecution(selected.source):owned?fileURLToPath(url):assetsBySource.get(original);
        }
        if(!target||target===fileURLToPath(url))return result;
        const routed=pathToFileURL(target);routed.search=url.search;routed.hash=url.hash;
        return resolveFile(routed);
      };
      const plainResult=(result:ReturnType<typeof next>)=>{
        if(!result.url.startsWith('file:'))return result;
        const url=new URL(result.url);
        if(/\.[cm]?tsx?$/.test(url.pathname))return canonical(result);
        if(executions.has(fileURLToPath(url))||outputOwners.has(fileURLToPath(url)))return canonical(result);
        plainLoads.add(result.url);return result;
      };
      const directRequest=(parentURL:string|undefined)=>{
        try{
          if(specifier.startsWith('file:'))return new URL(specifier);
          if(isAbsolute(specifier))return pathToFileURL(specifier);
          if(parentURL?.startsWith('file:')&&(specifier==='.'||specifier==='..'||specifier.startsWith('./')||specifier.startsWith('../')))
            return context.conditions.includes('require')?pathToFileURL(resolve(dirname(fileURLToPath(parentURL)),specifier)):new URL(specifier,parentURL);
        }catch{}
        return undefined;
      };
      const direct=directRequest(context.parentURL);
      const commonjs=context.conditions.includes('require');
      if(!commonjs&&specifier===bootstrapURL)return next(specifier,context);
      if(oracleFileUrlErrorProof({nodeMajor:nodeMajor,mode:commonjs?'cjs':'esm',specifier})){
        liveResolution();
        // Delegate the error unchanged, including Node's input/module fields.
        // A rejection proof cannot authorize an unexpected successful target.
        const result=next(specifier,context);
        return unprepared('oracle invalid file URL unexpectedly resolved: '+result.url);
      }
      const boot=direct&&bootstrap(direct);
      if(boot&&(!commonjs||isAbsolute(specifier)))return next(commonjs?fileURLToPath(boot):boot,context);
      if(builtin(specifier))return next(specifier,context);
      if(context.parentURL&&plainParents.has(context.parentURL))return plainResult(next(specifier,context));
      if(commonjs&&!isAbsolute(specifier))return unprepared('oracle unproved CommonJS route: '+specifier);
      if(direct){
        const original=sourceOf(direct);
        if(authoredInputs.has(original)){
          const url=pathToFileURL(original);url.search=direct.search;url.hash=direct.hash;
          const result=resolveFile(url);
          if(result.format==='commonjs')return plainResult(result);
          // An authored ESM entry keeps the governed captured route.
        }
      }
      if(!commonjs&&descriptor.resolution){
        if(JSON.stringify(context.conditions)!==JSON.stringify(descriptor.resolution.conditions.esm))return unprepared('oracle resolution conditions identity changed');
        const parentURL=context.parentURL&&governedOriginals.get(context.parentURL)||context.parentURL;
        const parentFile=parentURL?.startsWith('file:')?fileURLToPath(parentURL):undefined;
        // Validate the exact checker relation before a prepared route may use
        // it, including every occurrence of a deferred package-.ts import.
        const parent=parentFile&&executions.get(parentFile);if(parent)ownerImports.get(parent.source);
        const attributes=Object.fromEntries(Object.entries(context.importAttributes).sort(([a],[b])=>a.localeCompare(b,'en')));
        const key=parentFile?'resolve\0'+JSON.stringify([parentFile,specifier,attributes]):undefined;
        let saved=(key&&index.get(key)) as {url:string;format?:string;importAttributes?:Record<string,string|undefined>}|undefined;
        let entryRoute=false;
        // Node applies input-type to a file used as the initial entry only.
        // Keep that entry on the bounded live path so Node raises its own
        // ERR_INPUT_TYPE_NOT_ALLOWED. Imported files from eval keep their routes.
        // A possible spelling in NODE_OPTIONS also chooses that live path;
        // Node itself interprets the environment's quoting and option value.
        const stringEntry=context.parentURL===undefined&&(inputType());
        if(!saved&&!stringEntry&&direct&&sourceOf(direct)===descriptor.entry){
          const file=fileURLToPath(direct);saved=index.get(treeFor(file)?'entry\0'+file:'entry') as typeof saved;entryRoute=!!saved;
        }
        if(saved){
          if(typeof saved.url!=='string'||typeof saved.format!=='string'&&!saved.url.startsWith('node:'))return unprepared('oracle prepared Node route is invalid');
          if(saved.url.startsWith('node:'))return {...saved,shortCircuit:true};
          if(!saved.url.startsWith('file:'))return unprepared('oracle prepared Node route has no captured owner');
          const url=new URL(saved.url),file=fileURLToPath(url);
          if(!runtimeHashes.get(file)||!treeFor(file)&&!dependencyFiles.has(file))return unprepared('oracle prepared Node route has no captured owner: '+file);
          if(entryRoute&&direct){url.search=direct.search;url.hash=direct.hash;}
          return {...saved,url:url.href,shortCircuit:true};
        }
      }
      liveResolution();
      const extensions=extensionRegistry(commonjs);
      if(commonjs&&!extensions.matches)return unprepared('oracle CommonJS extension domain was not captured: '+specifier);
      if(context.parentURL&&governedOriginals.has(context.parentURL))context={...context,parentURL:governedOriginals.get(context.parentURL)};
      const parent=context.parentURL?.startsWith('file:')?executions.get(fileURLToPath(context.parentURL)):undefined;
      const mapped=parent&&ownerImports.get(parent.source)?.get(specifier);
      const actualSpecifier=mapped?pathToFileURL(route(mapped.execution)).href:specifier;
      const owners=parent?sources.get(parent.source):undefined;
      const contexts=owners&&owners.length>1?owners.map(owner=>({...context,parentURL:pathToFileURL(owner.execution).href})):[context];
      let planned:{owner:typeof context;specifier:string;driver?:boolean;facts?:HostObservation[]}[];
      try{planned=contexts.map(owner=>{
        const request=mapped?new URL(actualSpecifier):directRequest(owner.parentURL);let target=request&&new URL(request),tree=owner.parentURL?.startsWith('file:')?treeFor(fileURLToPath(owner.parentURL)):undefined;
        if(target){
          const file=fileURLToPath(target),original=sourceOf(target);
          if(file===executionDriver?.path)return {owner,specifier,driver:true as const};
          if(/\.[cm]?tsx?$/.test(target.pathname)){
            const canonical=tree?.identity(original),source=sources.has(original)?original:canonical&&sources.has(canonical)?canonical:undefined;
            if(!source)return unprepared('oracle TypeScript import was not prepared: '+original);
            const candidates=sources.get(source)!,selected=(tree&&candidates.find(item=>treeFor(item.execution)===tree))??candidates[0]!;
            target=pathToFileURL(selected.execution);target.search=request!.search;target.hash=request!.hash;tree=treeFor(selected.execution);
          }else if(outputOwners.has(file)){const selected=pathToFileURL(publishedExecution(outputOwners.get(file)!.source));selected.search=target.search;selected.hash=target.hash;target=selected;}
          else if(!treeFor(file)&&!(dependencyRoot&&file.startsWith(dependencyRoot+sep))){
            if(tree)target=pathToFileURL(join(tree.root,relative(parse(file).root,file)));
            else {const captured=assetsBySource.get(original);if(captured)target=pathToFileURL(captured);}
            target.search=request!.search;target.hash=request!.hash;
          }
          tree??=treeFor(fileURLToPath(target));
        }
        const domainRoot=tree?.root??(dependencyRoot&&(owner.parentURL?.startsWith('file:')&&fileURLToPath(owner.parentURL).startsWith(dependencyRoot+sep)||target&&fileURLToPath(target).startsWith(dependencyRoot+sep))?dependencyRoot:undefined);
        if(!domainRoot)return unprepared('oracle resolution context was not captured: '+specifier);
        if(commonjs&&target&&(target.search||target.hash))return unprepared('oracle unproved CommonJS URL identity: '+specifier);
        const proof=domainProofs.get(domainRoot)!({nodeMajor:nodeMajor,mode:commonjs?'cjs':'esm',specifier:actualSpecifier,
          parent:owner.parentURL?.startsWith('file:')?fileURLToPath(owner.parentURL):target?fileURLToPath(target):'',...(target?{direct:fileURLToPath(target)}:{}),extensions:extensions.keys});
        if(!proof.complete)return unprepared('oracle resolution context was not captured: '+specifier+'; '+proof.reason);
        return {owner,specifier:target?(commonjs?fileURLToPath(target)+target.search+target.hash:target.href):actualSpecifier,facts:runtimeQueryFacts(domainRoot,proof.queries)};
      });}catch(error){return instrument(error);}
      // All domains and their current typed answers are checked before any
      // owner calls Node, so a successful fallback cannot hide an unknown input.
      try{validateRuntimeObservations(planned.flatMap(item=>item.facts??[]),replayRuntime,now);}catch(error){return instrument(error);}
      const outcomes=planned.map(item=>{try{return {ok:true as const,result:next(item.specifier,item.owner)};}catch(error){return {ok:false as const,error};}});
      const first=outcomes[0]!;
      if(outcomes.some(outcome=>outcome.ok!==first.ok))return unprepared('ambiguous oracle emitted import contexts: '+specifier);
      if(!first.ok){
        if(outcomes.length>1){
          const describe=(error:unknown)=>{if(!(error instanceof Error))return undefined;const values:Record<string,unknown>={};for(const key of Object.getOwnPropertyNames(error).sort()){const descriptor=Object.getOwnPropertyDescriptor(error,key)!;if(!('value' in descriptor))return undefined;values[key]=descriptor.value;}try{return JSON.stringify(values);}catch{return undefined;}};
          const expected=describe(first.error);if(!expected||outcomes.some(outcome=>!outcome.ok&&describe(outcome.error)!==expected))return unprepared('ambiguous oracle emitted failure contexts: '+specifier);
        }
        throw first.error;
      }
      const results=outcomes.map(outcome=>{if(!outcome.ok)throw Error('inconsistent oracle resolution outcome');return outcome.result;});
      for(const result of results){
        if(result.url.startsWith('node:'))continue;
        if(!result.url.startsWith('file:'))return unprepared('oracle module URL has no captured owner: '+result.url);
        const file=fileURLToPath(result.url),owned=file===executionDriver?.path||treeFor(file)&&runtimeHashes.get(file)!==undefined||dependencyFiles.has(file)||outputOwners.has(file);
        if(!owned)return unprepared('oracle resolved module has no captured owner: '+result.url);
      }
      const keys=results.map(result=>JSON.stringify([result.url.startsWith('file:')?sourceOf(new URL(result.url))+new URL(result.url).search+new URL(result.url).hash:result.url,result.format??null]));
      if(keys.some(key=>key!==keys[0]))return unprepared('ambiguous oracle emitted import contexts: '+specifier);
      return canonical(first.result);
    },
    load(url,context,next){
      const loadCaptured=(target:string)=>{
        const file=fileURLToPath(target),expected=file===executionDriver?.path?executionDriver.sha256:runtimeHashes.get(file)??bootstrapFiles.get(file);
        if(!expected)return instrument(Error('oracle module has no matching captured owner: '+file));
        const selected=compiled(file),map=selected?.map;
        if(selected&&!file.endsWith('.json')&&!map)return instrument(Error('oracle prepared map route is missing: '+file));
        if(map?.kind==='file'){
          const selectedMap=selected!.execution+'.oracle.map';
          if(map.input.sha256===null){
            let present:boolean;try{present=pathPresent(selectedMap);}catch(error){return instrument(error);}
            if(present)return instrument(Error('oracle absent captured map appeared: '+selectedMap));
          }else{
            const expected=runtimeHashes.get(selectedMap);
            if(!expected||hashBytes(read(selectedMap))!==expected)return instrument(Error('oracle captured source map changed: '+selectedMap));
          }
        }
        const result=next(target,context);
        // A native addon is opened by Node itself. It retains the existing
        // exact owned-file check; source-bearing formats return these bytes.
        if(result.format==='addon'){
          if(hashBytes(read(file))!==expected)return instrument(Error('oracle captured addon changed: '+file));
          return result;
        }
        const source=result.source??read(file);
        const bytes=typeof source==='string'?Buffer.from(source):ArrayBuffer.isView(source)?Buffer.from(source.buffer,source.byteOffset,source.byteLength):Buffer.from(source);
        if(hashBytes(bytes)!==expected)return instrument(Error('oracle filesystem file changed: '+file));
        return result.source===undefined||result.source===null?{...result,source:bytes}:result;
      };
      if(url===bootstrapURL)return next(url,context);
      if(url.startsWith('file:')&&bootstrap(url))return loadCaptured(url);
      if(url.startsWith('file:')&&/\.[cm]?tsx?$/.test(new URL(url).pathname))return instrument(Error('oracle TypeScript import was not prepared: '+fileURLToPath(url)));
      if(plainLoads.has(url)&&url.startsWith('file:')){
        const file=fileURLToPath(url);
        // Some ordinary .js loads have no format yet. nextLoad is Node's
        // authority and returns bytes/format before the module executes.
        const result=next(url,context);
        if(result.format==='commonjs'||result.format==='json'||result.format==='addon'){
          if(result.format==='commonjs')plainReceipt(file);
          return result;
        }
        if(result.format===undefined||result.format===null)return instrument(Error('oracle plain Node transition format is unproved: '+url));
        const captured=assetsBySource.get(file),expected=captured&&runtimeHashes.get(captured);
        if(result.format!=='module'||!captured||!expected)return instrument(Error('oracle plain Node transition has no captured owner: '+url));
        const owned=pathToFileURL(captured);const original=new URL(url);owned.search=original.search;owned.hash=original.hash;
        governedOriginals.set(url,owned.href);
        return loadCaptured(owned.href);
      }
      if(url.startsWith('file:')){
        const file=fileURLToPath(url);
        if(file!==executionDriver?.path&&!treeFor(file)&&!(dependencyRoot&&file.startsWith(dependencyRoot+sep)))return instrument(Error('oracle module has no matching captured owner: '+file));
        return loadCaptured(url);
      }else if(!url.startsWith('node:'))return instrument(Error('oracle module URL has no captured owner: '+url));
      return next(url,context);
    },
  };
}

export type OracleChildState='reserved'|'begun'|'ready'|'launch-failed';
const eventJSONParse=JSON.parse,eventArrayIsArray=Array.isArray;
/** The parent reader and private launch observer share one exact grammar. */
export function parseOracleLoaderEvents(raw:string){
  if(!raw.endsWith('\n')||!raw.trim())throw Error('oracle loader status is empty or truncated');
  const children=new Map<string,OracleChildState>();let ready=false,instrument:string|undefined;
  for(const line of raw.slice(0,-1).split('\n')){
    const event=eventJSONParse(line);
    if(!event||typeof event!=='object'||eventArrayIsArray(event)||event.version!==1)throw Error('invalid oracle loader status');
    if(['child-start','child-begin','child-ready','child-launch-failed'].includes(event.status)){
      if(Object.keys(event).length!==3||typeof event.execution!=='string'||!/^execution-[A-Za-z0-9-]+$/.test(event.execution))throw Error('invalid oracle child event');
      const previous=children.get(event.execution);
      if(event.status==='child-start'&&previous===undefined)children.set(event.execution,'reserved');
      else if(event.status==='child-begin'&&previous==='reserved')children.set(event.execution,'begun');
      else if(event.status==='child-ready'&&previous==='begun')children.set(event.execution,'ready');
      else if(event.status==='child-launch-failed'&&previous==='reserved')children.set(event.execution,'launch-failed');
      else throw Error('unknown, duplicate or out-of-order oracle child completion');
    }else if(event.status==='ready'&&Object.keys(event).length===2)ready=true;
    else if(event.status==='instrument'&&Object.keys(event).length===3&&typeof event.reason==='string')instrument??=event.reason;
    else throw Error('invalid oracle loader status');
  }
  return {ready,instrument,children};
}
