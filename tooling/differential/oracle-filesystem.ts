// Filesystem answers, including unsuccessful lookups, are oracle inputs.
// This module uses builtins only: application loaders never import the emitter.
import {createHash} from 'node:crypto';
import {snapshotHash,snapshotSlot,SNAPSHOT_SLOT_BYTES,MAX_SNAPSHOT_SLOTS,MAX_SNAPSHOT_BUCKET_RECORDS,MAX_SNAPSHOT_BUCKET_BYTES,type SnapshotMovedRecord,type SnapshotSlotIndex,type OracleSnapshotReference} from './oracle-runtime.ts';
export {dependencySealIdentity,dependencySealReady,dependencySealError,ownsDependencyRun,DEPENDENCY_SEAL_FIELDS,checkerImportIdentity,readOracleSnapshotIndex} from './oracle-runtime.ts';
export type {DependencySealIdentity,DependencyRunSeal,CheckerImportRelation,OracleSnapshotReference} from './oracle-runtime.ts';

import {mkdirSync,writeFileSync,readFileSync,readdirSync,readlinkSync,realpathSync,statSync,lstatSync,type Stats} from 'node:fs';
import {dirname,isAbsolute,join,parse,relative,resolve,sep} from 'node:path';
import {oracleRuntimeNow,validateRuntimeObservations,sameOracleObservation,type ObservationKind,type DirectoryEntries,type HostObservation,type FileStat} from './oracle-runtime.ts';
export {OraclePathPrefixes,capturedModuleIdentity,OracleResolutionDomain,ORACLE_NODE_RESOLUTION_RECIPE,oracleLegacyMainQueries} from './oracle-runtime.ts';
export type {ObservationKind,DirectoryEntries,HostObservation,CapturedModulePath,CapturedAlias,ResolutionPackageFact,ResolutionDomainRecord,SparseResolutionDomainRecord,ResolutionQuery,ResolutionProof} from './oracle-runtime.ts';

const digest=(bytes:Buffer)=>createHash('sha256').update(bytes).digest('hex');
export function capturedPackageMetadata(directory:string):{valid:boolean;main:string|null;name:string|null;exports:unknown}{
  return parseOraclePackageMetadata(readFileSync(join(directory,'package.json'),'utf8'));
}
export function parseOraclePackageMetadata(bytes:string):{valid:boolean;main:string|null;name:string|null;exports:unknown}{
  const text=bytes.replace(/^\uFEFF/,'');
  let data:unknown;try{data=JSON.parse(text);}catch{return {valid:false,main:null,name:null,exports:null};}
  const value=data&&typeof data==='object'?data as {main?:unknown;name?:unknown;exports?:unknown}:{};
  return {valid:true,main:typeof value.main==='string'?value.main:null,name:typeof value.name==='string'?value.name:null,exports:value.exports??null};
}
// A POSIX pathname ends at its first NUL byte, so no file is named by a path
// containing one. Such a path is absent by its spelling alone, as Node's own
// resolver answers (MODULE_NOT_FOUND); fs refuses it before any syscall.
const unnameable=(path:string)=>path.includes('\0');
/** The one host lookup rule: an unnameable path, ENOENT and ENOTDIR (and a
 * reader's own extra code) are its absent answer; every other error fails. */
function lookup<T>(path:string,missing:T,read:()=>T,alsoAbsent?:string):T{
  if(unnameable(path))return missing;
  try{return read();}
  catch(error){const code=(error as NodeJS.ErrnoException).code;if(code==='ENOENT'||code==='ENOTDIR'||code!==undefined&&code===alsoAbsent)return missing;throw error;}
}
const compare=(a:string,b:string)=>Buffer.compare(Buffer.from(a),Buffer.from(b));
const metadata=(path:string):Stats|null=>lookup<Stats|null>(path,null,()=>statSync(path));
const statFact=(value:ReturnType<typeof metadata>):FileStat|null=>value===null?null:{mode:value.mode,size:value.size,mtimeMs:value.mtime.getTime()};
const bytes=(path:string):Buffer|null=>lookup<Buffer|null>(path,null,()=>readFileSync(path));
const names=(path:string):Buffer[]=>lookup<Buffer[]>(path,[],()=>readdirSync(path,{encoding:'buffer'}));
function directoryEntries(path:string):DirectoryEntries{
  const result:DirectoryEntries={files:[],directories:[]};
  for(const raw of names(path)){
    const name=raw.toString('utf8');
    if(!Buffer.from(name).equals(raw))throw Error('oracle filesystem directory has a non-UTF8 name: '+path);
    const info=metadata(path+sep+name); // Follow links, as the SDK host does.
    if(info?.isFile())result.files.push(name);else if(info?.isDirectory())result.directories.push(name);
  }
  result.files.sort(compare);result.directories.sort(compare);return result;
}
function runtimeEntries(path:string):string[]{
  return names(path).map(raw=>{const name=raw.toString('utf8');if(!Buffer.from(name).equals(raw))throw Error('oracle runtime directory has a non-UTF8 name: '+path);return name;}).sort(compare);
}
const runtimeKind=(path:string):string|null=>lookup<string|null>(path,null,()=>{const info=lstatSync(path);return info.isSymbolicLink()?'symlink':info.isFile()?'file':info.isDirectory()?'directory':'other';});
const physicalPath=(path:string):string=>lookup(path,path,()=>realpathSync.native(path));
const linkText=(path:string):string|null=>lookup<string|null>(path,null,()=>{
  if(!lstatSync(path).isSymbolicLink())return null;const bytes=readlinkSync(path,{encoding:'buffer'}),text=bytes.toString('utf8');if(!Buffer.from(text).equals(bytes))throw Error('oracle filesystem link has a non-UTF8 target: '+path);return text;
},'EINVAL');
function answer(kind:ObservationKind,path:string):HostObservation['value']{return query(liveQueries,kind,path);}
export {answer as readHostObservation};
export function validateHostObservations(observations:HostObservation[],read:(kind:ObservationKind,path:string)=>HostObservation['value']=answer,now?:()=>number):{count:number;wallMs:number}{return validateRuntimeObservations(observations,read,now);}
export type InputIdentity={state:'resolved';path:string}|{state:'missing'|'not-directory';path:string;component:string;kind:string|null};

export type OracleFilesystemQueries={
  bytes(path:string):Buffer|null;
  metadata(path:string):Stats|null;
  directoryEntries(path:string):DirectoryEntries;
  physicalPath(path:string):string;
  linkText(path:string):string|null;
  runtimeEntries(path:string):string[];
  runtimeKind(path:string):string|null;
  now():number;
};
const liveQueries:OracleFilesystemQueries={bytes,metadata,directoryEntries,physicalPath,linkText,runtimeEntries,runtimeKind,now:oracleRuntimeNow};
function query(queries:OracleFilesystemQueries,kind:ObservationKind,path:string):HostObservation['value']{
  switch(kind){
    case 'file':{const value=queries.bytes(path);return value===null?null:digest(value);}
    case 'fileExists':return queries.metadata(path)?.isFile()??false;
    case 'directoryExists':return queries.metadata(path)?.isDirectory()??false;
    case 'entries':return queries.directoryEntries(path);
    case 'realpath':return queries.physicalPath(path);
    case 'readlink':return queries.linkText(path);
    case 'runtimeEntries':return queries.runtimeEntries(path);
    case 'runtimeKind':return queries.runtimeKind(path);
    case 'stat':return statFact(queries.metadata(path));
  }
}

/** One instance per preparation worker; reset between fully drained batches. */
export class OracleFilesystem{
  private observations=new Map<string,HostObservation>();
  private readonly onObservation:((row:HostObservation)=>void)|undefined;
  private readonly queries:OracleFilesystemQueries;
  constructor(onObservation?:(row:HostObservation)=>void,queries:OracleFilesystemQueries=liveQueries){
    this.onObservation=onObservation;this.queries=queries;
  }
  clear(){this.observations.clear();}
  private record<T extends HostObservation['value']>(kind:ObservationKind,path:string,value:T):T{
    path=resolve(path);
    // An unnameable path's answer is fixed by its spelling, not observed of the
    // host: it never enters a snapshot, so no replayer needs to read it.
    if(unnameable(path))return value;
    const key=JSON.stringify([kind,path]),previous=this.observations.get(key);
    if(previous&&!sameOracleObservation(previous.value,value))throw Error(`oracle filesystem ${kind} changed during preparation: ${path}`);
    const row={kind,path,value};this.observations.set(key,row);this.onObservation?.(row);return value;
  }
  readBytes(path:string):Buffer|null{
    path=resolve(path);const value=this.queries.bytes(path);this.record('file',path,value===null?null:digest(value));return value;
  }
  readFile=(path:string):string|null=>this.readBytes(path)?.toString('utf8')??null;
  fileExists=(path:string):boolean=>{path=resolve(path);return this.record('fileExists',path,this.queries.metadata(path)?.isFile()??false);};
  directoryExists=(path:string):boolean=>{path=resolve(path);return this.record('directoryExists',path,this.queries.metadata(path)?.isDirectory()??false);};
  getAccessibleEntries=(path:string):DirectoryEntries=>{path=resolve(path);return this.record('entries',path,this.queries.directoryEntries(path));};
  realpath=(path:string):string=>{path=resolve(path);return this.record('realpath',path,this.queries.physicalPath(path));};
  readlink=(path:string):string|null=>{path=resolve(path);return this.record('readlink',path,this.queries.linkText(path));};
  runtimeEntries=(path:string):string[]=>{path=resolve(path);return this.record('runtimeEntries',path,this.queries.runtimeEntries(path));};
  runtimeKind=(path:string):string|null=>{path=resolve(path);return this.record('runtimeKind',path,this.queries.runtimeKind(path));};
  /** Preserve the SDK's actual mode/size/mtime answer, rather than its optional
   * fakeStat policy. Captured values remain primitive and JSON-portable. */
  stat=(path:string):NonNullable<ReturnType<typeof metadata>>|undefined=>{
    path=resolve(path);const value=this.queries.metadata(path);this.record('stat',path,statFact(value));return value??undefined;
  };
  /** Canonical reader capture records the actual followed identity, including
   * dangling targets. lstat/readlink facts retain each in-root component; a
   * final lstat/readlink query deliberately does not follow its final link.
   * A stopped component stays explicit. These are current filesystem facts,
   * never the return value of a previously observed syscall attempt. */
  inputIdentity(path:string,boundary:string,followFinal=true,externalFact?:(row:HostObservation)=>void):InputIdentity{
    if(!isAbsolute(path)||path.includes('\0'))throw Error('reader input identity needs an absolute pathname');
    boundary=resolve(boundary);let links=0,directoryRequired=path.endsWith(sep);
    const inside=(path:string)=>{const part=relative(boundary,path);return part!=='..'&&!part.startsWith('..'+sep)&&!isAbsolute(part);};
    // The source boundary is already canonical. Slice only its literal prefix;
    // resolve()/relative() would erase a symlink or failed component before '..'.
    const rooted=path===boundary||path.startsWith(boundary+sep);
    let current=rooted?boundary:parse(path).root,parts=path.slice(current.length).split(sep).filter(Boolean);
    const seen=new Set<string>();if(inside(current))this.runtimeKind(current);
    while(parts.length){
      const state=JSON.stringify([current,parts]);if(seen.has(state))throw Error('reader input alias cycle: '+path);seen.add(state);
      const part=parts.shift()!;if(part==='.')continue;if(part==='..'){current=dirname(current);continue;}
      current=join(current,part);
      const local=inside(current),kind=local?this.runtimeKind(current):this.queries.runtimeKind(current),final=parts.length===0;
      if(!local)externalFact?.({kind:'runtimeKind',path:current,value:kind});
      if(kind==='symlink'&&(!final||followFinal||directoryRequired)){
        const text=this.readlink(current);if(text===null)throw Error('reader input alias changed during capture: '+current);
        if(++links>64)throw Error('reader input alias chain exceeds its bound: '+path);
        if(final&&text.endsWith(sep))directoryRequired=true;
        current=isAbsolute(text)?parse(text).root:dirname(current);
        parts=[...text.split(sep).filter(Boolean),...parts];
      }else if(kind===null||(!final||directoryRequired)&&kind!=='directory'){
        // Do not normalize a failed component followed by '..' into a path
        // the kernel never reached. The recorded component retains the cause.
        return {state:kind===null?'missing':'not-directory',path:final?current:path,component:current,kind};
      }
    }
    return {state:'resolved',path:current};
  }
  projectFor(entry:string):string|null{
    for(let dir=resolve(entry,'..');;dir=resolve(dir,'..')){
      const config=dir+sep+'tsconfig.json';if(this.fileExists(config))return config;
      if(dir===resolve(dir,'..'))return null;
    }
  }
  observe=(kind:ObservationKind,path:string):HostObservation['value']=>query(this.queries,kind,path);
  validate(observations:HostObservation[]){return validateHostObservations(observations,this.observe,this.queries.now);}
  merge(observations:HostObservation[]){
    this.validate(observations);
    for(const observation of observations)this.record(observation.kind,observation.path,observation.value);
  }
  captured(exclude:readonly string[]|((path:string)=>boolean)=[]):HostObservation[]{
    const excluded=typeof exclude==='function'?exclude:(path:string)=>exclude.some(root=>path===root||path.startsWith(root+sep));
    return [...this.observations.values()].filter(item=>!excluded(item.path))
      .sort((a,b)=>compare(a.kind,b.kind)||compare(a.path,b.path));
  }
}


/**
 * Publication only. The table authenticates bounded independently read
 * buckets. A record whose JSON would carry its bucket past the bucket bound is
 * moved out of it: its JSON is written as content-addressed chunks, none past
 * that bound, and its row names them, `[key, null, {sha256, bytes, chunks}]`.
 * A bucket's largest records leave first, by size and then key, until it fits,
 * and a bucket that fits moves nothing.
 */
export function writeOracleSnapshotIndex(directory:string,records:Iterable<readonly [string,unknown]>):OracleSnapshotReference{
  mkdirSync(join(directory,'runtime-index'),{recursive:true});
  const entries:[string,unknown][]=[],keys=new Set<string>();
  for(const [key,value] of records){
    if(typeof key!=='string'||keys.has(key))throw Error('oracle snapshot record key is invalid or duplicate');
    keys.add(key);entries.push([key,value]);
  }
  let slots=Math.min(MAX_SNAPSHOT_SLOTS,2**Math.ceil(Math.log2(Math.max(1,entries.length/2)))),groups:[string,unknown][][];
  for(;;){
    groups=Array.from({length:slots},()=>[]);for(const row of entries)groups[snapshotSlot(row[0],slots)]!.push(row);
    const largest=groups.reduce((max,rows)=>Math.max(max,rows.length),0);
    if(largest<=16||slots===MAX_SNAPSHOT_SLOTS){if(largest>MAX_SNAPSHOT_BUCKET_RECORDS)throw Error('oracle snapshot metadata bucket exceeds its record bound');break;}
    slots*=2;
  }
  const put=(bytes:Buffer,extension:'json'|'bin'):OracleSnapshotReference=>{
    const sha256=snapshotHash(bytes).toString('hex'),path='runtime-index/'+sha256+'.'+extension,file=join(directory,path);
    try{writeFileSync(file,bytes,{flag:'wx',mode:0o400});}
    catch(error){if((error as NodeJS.ErrnoException).code!=='EEXIST'||!readFileSync(file).equals(bytes))throw error;}
    return {path,sha256};
  };
  const moved=(value:string):SnapshotMovedRecord=>{
    const json=Buffer.from(value),chunks:{sha256:string;bytes:number}[]=[];
    for(let at=0;at<json.length;at+=MAX_SNAPSHOT_BUCKET_BYTES){const part=json.subarray(at,at+MAX_SNAPSHOT_BUCKET_BYTES);chunks.push({sha256:put(part,'bin').sha256,bytes:part.length});}
    return {sha256:snapshotHash(json).toString('hex'),bytes:json.length,chunks};
  };
  const table=Buffer.alloc(slots*SNAPSHOT_SLOT_BYTES),buckets:Buffer[]=[];let offset=0;
  for(let slot=0;slot<slots;slot++){
    const rows=groups[slot]!;if(!rows.length)continue;
    rows.sort((a,b)=>compare(a[0],b[0]));
    // The bucket is these rows' JSON as JSON.stringify writes it, so sizes are
    // known before any of it is built, and nothing outgrows the bound in memory.
    const values=rows.map(([,value])=>JSON.stringify(value)??'null'),texts=rows.map(([key],at)=>'['+JSON.stringify(key)+','+values[at]+']');
    const head=`{"version":1,"slot":${slot},"entries":[`,tail=']}\n',size=(text:string)=>Buffer.byteLength(text);
    let bytes=size(head)+size(tail)+texts.length-1+texts.reduce((sum,text)=>sum+size(text),0);
    if(bytes>MAX_SNAPSHOT_BUCKET_BYTES){
      const order=texts.map((text,at)=>({at,bytes:size(text)})).sort((a,b)=>b.bytes-a.bytes||compare(rows[a.at]![0],rows[b.at]![0]));
      for(const {at,bytes:was} of order){
        texts[at]=JSON.stringify([rows[at]![0],null,moved(values[at]!)]);bytes+=size(texts[at]!)-was;
        if(bytes<=MAX_SNAPSHOT_BUCKET_BYTES)break;
      }
    }
    const bucket=Buffer.from(head+texts.join(',')+tail);
    if(bucket.length>MAX_SNAPSHOT_BUCKET_BYTES||offset+bucket.length>=2**32)throw Error('oracle snapshot metadata data exceeds its byte bound');
    table.writeUInt32LE(offset,slot*SNAPSHOT_SLOT_BYTES);table.writeUInt32LE(bucket.length,slot*SNAPSHOT_SLOT_BYTES+4);snapshotHash(bucket).copy(table,slot*SNAPSHOT_SLOT_BYTES+8);
    buckets.push(bucket);offset+=bucket.length;
  }
  const data=Buffer.concat(buckets),descriptor:SnapshotSlotIndex={version:2,slots,slotBytes:40,table:put(table,'bin'),data:{...put(data,'bin'),bytes:data.length}};
  return put(Buffer.from(JSON.stringify(descriptor)+'\n'),'json');
}
