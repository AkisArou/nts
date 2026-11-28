// The full check refreshes stale projections after landing. The records step
// independently rebuilds an edited current-key candidate before accepting it.
import {createHash} from 'node:crypto';
import {existsSync,lstatSync,readFileSync,realpathSync} from 'node:fs';
import {isAbsolute,join,relative,resolve,sep} from 'node:path';
import {runAsCommand} from '../differential/command-entry/main.ts';
import {cargoRuntimeTargets,cargoInputPaths} from './cargo-inputs.ts';
import {RUST_RUNTIME_DECLARATIONS} from './rust-selector-selection.ts';
import {readRustRuntimeManifest} from './rust-runtime-declarations.ts';
import {buildRustSelectorMaterial,publishRustSelectorRecord} from './rust-selector-build.ts';
import {cargoInputNames} from './cargo-input-population.ts';
import {selectorInstalledSdk,selectorTrackedFiles} from './rust-selector-inputs.ts';
import {RUST_SELECTOR_RECORD,rustSelectorKeyInputs,type RustSelectorCandidate,type RustSelectorKeyInputs,type RustSelectorRecord,encodeRustSelectorRecord,loadRustSelectorCandidate,parseRustSelectorRecord,validateRustSelectorKey,MAX_RUST_SELECTOR_RECORD_BYTES} from './rust-selector-record.ts';
import {acceptedRustSelectorRecord,verifyRustSelectorDerivation} from './rust-selector.ts';
import {withCommittedSelectorSource,selectorQuestion,type CommittedSelectorSource} from './owed-range.ts';
import {gitArguments} from './git-arguments/main.ts';
import {projectDiscoveryOwner,type ProjectRequest} from './project-discovery.ts';
import {selectorHash} from './rust-selector-material.ts';
import {readHostObservation} from '../differential/oracle-filesystem.ts';
import type {DependencyCatalogTrust} from '../inputs/dependency-catalog.ts';

export const RUST_SELECTOR_CASE=RUST_RUNTIME_DECLARATIONS;
function inputs(root:string,dependencyCatalog:DependencyCatalogTrust|null){
  const installed=selectorInstalledSdk(),inventory=cargoRuntimeTargets(root),tracked=selectorTrackedFiles(root);
  const key={roots:{source:root,sdk:installed.root,native:installed.nativeRoot},inventory,tracked,sdk:selectorInstalledSdk};
  const build=()=>buildRustSelectorMaterial({sourceRoot:root,manifest:readRustRuntimeManifest(join(root,RUST_RUNTIME_DECLARATIONS)),inventory:()=>cargoRuntimeTargets(root),
    declarations:RUST_RUNTIME_DECLARATIONS,cargoInputs:cargoInputPaths(root),tracked:()=>selectorTrackedFiles(root),installed,dependencyCatalog});
  return {key,build};
}
/** What one records run wrote: each record path it changed from clean
 * committed bytes, with the SHA-256 of the bytes it left there. Its rows are
 * checked against their own sources when the delta is applied. */
export type RecordRunWrites=ReadonlyMap<string,string>;
const NO_WRITES:RecordRunWrites=new Map();
export type DirtyEntry={path:string;content:boolean};
/** Porcelain v2 entries, with a rename's original path. `content` marks an
 * edit that keeps the path's presence, type and mode. */
export function selectorDirtyEntries(text:string):DirtyEntry[]{
  const fields=text.split('\0'),entries:DirtyEntry[]=[];
  for(let at=0;at<fields.length;at++){
    const field=fields[at]!;if(!field)continue;
    const parts=field.split(' '),kind=parts[0],name=(index:number)=>{const path=parts.slice(index).join(' ');if(!path)throw Error('Rust selector source fence: malformed status entry');return path;};
    if(kind==='1'){const modes=parts.slice(3,6);entries.push({path:name(8),content:/^[.M]{2}$/.test(parts[1]??'')&&modes[0]===modes[1]&&modes[1]===modes[2]});}
    else if(kind==='2'){entries.push({path:name(9),content:false});const original=fields[++at];if(!original)throw Error('Rust selector source fence: rename without its original path');entries.push({path:original,content:false});}
    else if(kind==='u')entries.push({path:name(10),content:false});
    else throw Error('Rust selector source fence: unknown status entry: '+field);
  }
  return entries;
}
const ancestors=(path:string)=>{const result:string[]=[];for(let at=path;;){const slash=at.lastIndexOf('/');at=slash<0?'':at.slice(0,slash);result.push(at);if(!at)return result;}};
type Scope={tree:true}|{tree:false;keys:RustSelectorKeyInputs[]};
/** A change is relevant when the scope observes it. Content edits matter only
 * at an observed path; a membership change also under an observed directory or
 * as a Cargo input name. A content edit this run itself wrote is a delta row. */
function relevant(digest:(path:string)=>string,scope:Scope,entry:DirtyEntry,writes:RecordRunWrites):boolean{
  if(scope.tree)return entry.path!==RUST_SELECTOR_RECORD;
  if(!observesChange(scope.keys,entry))return false;
  const written=entry.content?writes.get(entry.path):undefined;
  return written===undefined||digest(entry.path)!==written;
}
/** Whether a change at a path alters what these keys observe. Membership is
 * matched through byte, alias and membership ancestors. Exact directory type
 * and identity queries are replayed by the fence; they grant no subtree reach. */
export function observesChange(keys:readonly RustSelectorKeyInputs[],entry:DirtyEntry):boolean{
  const observed=(path:string)=>path===RUST_RUNTIME_DECLARATIONS||keys.some(key=>key.paths.has(path));
  if(entry.content)return observed(entry.path);
  return observed(entry.path)||cargoInputNames([entry]).length>0||
    ancestors(entry.path).some(path=>keys.some(key=>key.subtrees.has(path)||key.members.has(path)||key.populations.has(path)));
}
/** At apply, a selector row keyed to committed sources is stale when another
 * row of the same delta changes a path its key observes. */
export function rustSelectorDeltaConflict(root:string,body:string,others:readonly {record:string}[],exists:(path:string)=>boolean=existsSync):string|undefined{
  const keys=[rustSelectorKeyInputs(parseRustSelectorRecord(JSON.parse(body) as unknown))];
  const other=others.find(row=>row.record!==RUST_SELECTOR_RECORD&&observesChange(keys,{path:row.record,content:exists(join(root,row.record))}));
  return other&&`its key observes ${other.record}, which another row of this delta changes`;
}
function sourceRootIdentity(root:string){
  try{
    const info=lstatSync(root,{bigint:true});
    if(!info.isDirectory()||info.isSymbolicLink())throw Error('not a physical directory');
    return {dev:info.dev,ino:info.ino,physical:realpathSync.native(root)};
  }catch(error){throw Error('Rust selector source root is not an owned directory: '+root,{cause:error});}
}
type FenceState={head:string;dirty:readonly DirtyEntry[]};
interface FenceObservations<Source extends {revision:string}>{
  state():FenceState;
  committed<T>(run:(source:Source)=>T):T;
  declarations(source:Source):boolean;
  observe<T>(source:Source,run:(observeKeys:(keys:RustSelectorKeyInputs)=>void)=>T):T;
  changedQueries():boolean;
  digest(path:string):string;
  sameRoot():void;
}

/** Assess the complete before/after source fence over an owned revision. */
export function selectorSourceFence<T,Source extends {revision:string}>(
  root:string,tree:boolean,writes:RecordRunWrites,fx:FenceObservations<Source>,
  operation:(source:Source,observe:(record:RustSelectorRecord)=>void)=>T,
):T{
  const before=fx.state(),keys:RustSelectorKeyInputs[]=[],scope:Scope=tree?{tree:true}:{tree:false,keys};
  const dirty=(entries:readonly DirtyEntry[])=>entries.some(entry=>relevant(fx.digest,scope,entry,writes))
    ||entries.some(entry=>!entry.content)&&fx.changedQueries();
  let assessed=false;
  const result=fx.committed(source=>{
    if(source.revision!==before.head)throw Error('Rust selector committed source moved before preparation');
    if(!fx.declarations(source)){const value=operation(source,()=>{});fx.sameRoot();return value;}
    if(dirty(before.dirty))throw Error('Rust selector derivation requires committed source inputs: '+root);
    assessed=true;
    const value=fx.observe(source,observe=>operation(source,record=>{
      const inputs=rustSelectorKeyInputs(record);
      keys.push(inputs);
      observe(inputs);
    }));
    fx.sameRoot();
    if(dirty(before.dirty))throw Error('Rust selector derivation requires committed source inputs: '+root);
    return value;
  });
  const after=fx.state();
  if(after.head!==before.head||assessed&&dirty(after.dirty))throw Error('Rust selector committed source changed during assessment');
  return result;
}

function fenced<T>(root:string,tree:boolean,writes:RecordRunWrites,operation:(source:CommittedSelectorSource,observe:(record:RustSelectorRecord)=>void)=>T):T{
  root=resolve(root);
  const identity=sourceRootIdentity(root);
  const sameRoot=()=>{
    const current=sourceRootIdentity(root);
    if(current.dev!==identity.dev||current.ino!==identity.ino||current.physical!==identity.physical)
      throw Error('Rust selector source root changed during assessment: '+root);
  };
  const question=(args:string[])=>selectorQuestion('git',gitArguments(args),{purpose:'Rust selector committed source fence',cwd:root,maxBuffer:64<<20});
  const state=()=>{
    sameRoot();
    const value={head:question(['rev-parse','--verify','HEAD']).trim(),dirty:selectorDirtyEntries(question(['status','--porcelain=v2','-z','--untracked-files=no']))};
    sameRoot();return value;
  };
  const projects=new Map<string,{request:ProjectRequest;files:string}>();
  const facts=new Map<string,{query:RustSelectorKeyInputs['facts'][number];answer:string}>();
  const factAnswer=(source:string,query:RustSelectorKeyInputs['facts'][number])=>{
    let value=readHostObservation(query.kind,join(source,query.path));
    if(query.kind==='realpath'&&typeof value==='string'){
      const name=relative(source,value);
      if(name!=='..'&&!name.startsWith('..'+sep)&&!isAbsolute(name))value='<source>/'+name;
    }
    return selectorHash(value);
  };
  const queryChanges=()=>{
    for(const {query,answer} of facts.values())if(factAnswer(root,query)!==answer)return true;
    if(!projects.size)return false;
    const owner=projectDiscoveryOwner(root);
    try{for(const {request,files} of projects.values())if(selectorHash(owner.read(request).files)!==files)return true;}
    finally{owner.close();}
    return false;
  };
  const observe:FenceObservations<CommittedSelectorSource>['observe']=(source,run)=>{
    const discovery=projectDiscoveryOwner(source.tree);
    try{return run(inputs=>{
      for(const query of inputs.facts){
        const key=JSON.stringify(query);
        if(!facts.has(key))facts.set(key,{query,answer:factAnswer(source.tree,query)});
      }
      // A stale candidate can name an old match. The fence compares the same
      // query at committed and working sources, never against stale answers.
      for(const {request} of inputs.projects){
        // A removed committed config makes the candidate stale; it no longer
        // supplies a discovery operation to fence. Its exact path stays keyed.
        if(!existsSync(join(source.tree,request.path)))continue;
        const key=JSON.stringify(request);
        if(!projects.has(key))projects.set(key,{request,files:selectorHash(discovery.read(request).files)});
      }
    });}finally{discovery.close();}
  };
  return selectorSourceFence(root,tree,writes,{
    state,committed:run=>withCommittedSelectorSource(root,run),
    declarations:source=>existsSync(join(source.tree,RUST_RUNTIME_DECLARATIONS)),
    observe,changedQueries:queryChanges,sameRoot,
    digest:path=>createHash('sha256').update(readFileSync(join(root,path))).digest('hex'),
  },operation);
}
/** Derivation observes committed sources; the candidate remains the caller's
 * independently bounded working body. Ignored outputs never enter this key.
 * With no key to bound it, the fence covers every tracked path but the record. */
export function withRustSelectorSource<T>(root:string,operation:(source:CommittedSelectorSource)=>T):T{
  return fenced(root,true,NO_WRITES,source=>operation(source));
}
/** The fence covers the declarations and exactly what each observed key
 * reads, minus the content this records run wrote from clean bytes. */
export function withKeyedRustSelectorSource<T>(root:string,writes:RecordRunWrites,operation:(source:CommittedSelectorSource,observe:(record:RustSelectorRecord)=>void)=>T):T{
  return fenced(root,false,writes,operation);
}
type ObserveRecord=(record:RustSelectorRecord)=>void;
interface SelectorRecordEffects<Source>{
  fence<T>(root:string,writes:RecordRunWrites,run:(source:Source,observe:ObserveRecord)=>T):T;
  declarations(source:Source):boolean;
  exists(path:string):boolean;
  load(source:Source,path:string):RustSelectorCandidate;
  verify(source:Source,root:string,path:string,observe:ObserveRecord,report:(message:string)=>void):string|undefined;
  build(source:Source):RustSelectorRecord;
  publish(path:string,record:RustSelectorRecord):void;
  current(source:Source,record:RustSelectorRecord):boolean;
}

export function selectorRecordOperations<Source>(fx:SelectorRecordEffects<Source>){
  return {
    rustSelectorPending(root:string,writes:RecordRunWrites=NO_WRITES):boolean{
      return fx.fence(root,writes,(source,observe)=>{
        if(!fx.declarations(source))return false;
        const path=join(root,RUST_SELECTOR_RECORD);
        if(!fx.exists(path))return true;
        const candidate=fx.load(source,path);
        if(candidate.record)observe(candidate.record);
        return candidate.state==='pending';
      });
    },
    checkRustSelectorRecord(root:string,report:(message:string)=>void):void{
      // Reports wait for both fences: a refused assessment reports nothing.
      const reports:string[]=[];
      const result=fx.fence(root,NO_WRITES,(source,observe)=>{
        if(!fx.declarations(source))return;
        const path=join(root,RUST_SELECTOR_RECORD);
        if(!fx.exists(path)){reports.push(`pending: ${RUST_SELECTOR_CASE} is not recorded in ${RUST_SELECTOR_RECORD} yet`);return;}
        return fx.verify(source,root,path,observe,message=>{reports.push(message);});
      });
      for(const message of reports)report(message);
      if(result!==undefined)report('Rust selector record '+result);
    },
    recordRustSelector(root:string,writes:RecordRunWrites=NO_WRITES):void{
      // Publication follows source/installation drain and both fences.
      const record=fx.fence(root,writes,(source,observe)=>{
        const record=fx.build(source);observe(record);return record;
      });
      fx.publish(join(root,RUST_SELECTOR_RECORD),record);
    },
    /** An applying candidate body supplies no source authority. */
    rustSelectorSourceKey(root:string,body:string,writes:RecordRunWrites=NO_WRITES):string|undefined{
      if(Buffer.byteLength(body)>MAX_RUST_SELECTOR_RECORD_BYTES)throw Error('Rust selector record exceeds committed size budget');
      const record=parseRustSelectorRecord(JSON.parse(body) as unknown);
      return fx.fence(root,writes,(source,observe)=>{
        observe(record);
        return fx.declarations(source)&&fx.current(source,record)?record.keySha256:undefined;
      });
    },
  };
}

export const {rustSelectorPending,checkRustSelectorRecord,recordRustSelector,rustSelectorSourceKey}=selectorRecordOperations<CommittedSelectorSource>({
  fence:withKeyedRustSelectorSource,
  declarations:source=>existsSync(join(source.tree,RUST_RUNTIME_DECLARATIONS)),
  exists:existsSync,
  load:(source,path)=>loadRustSelectorCandidate(path,inputs(source.tree,source.dependencyCatalog).key),
  verify:(source,root,candidatePath,observe,report)=>{
    const {key,build}=inputs(source.tree,source.dependencyCatalog);
    return verifyRustSelectorDerivation({root:source.tree,candidatePath,key,observe,
      accepted:()=>acceptedRustSelectorRecord(root),build:()=>encodeRustSelectorRecord(build()),report});
  },
  build:source=>encodeRustSelectorRecord(inputs(source.tree,source.dependencyCatalog).build()),
  publish:publishRustSelectorRecord,
  current:(source,record)=>validateRustSelectorKey(record,inputs(source.tree,source.dependencyCatalog).key).state==='key-current',
});
/** A records run names what it wrote as `--run-written <sha256>:<path>`. */
export function runWritesArguments(writes:RecordRunWrites):string[]{
  return [...writes].sort(([a],[b])=>a.localeCompare(b,'en')).flatMap(([path,sha256])=>['--run-written',sha256+':'+path]);
}
export function parseWriteArguments(args:readonly string[]):RecordRunWrites{
  if(args[0]!=='--write')throw Error('usage: rust-selector-write.ts --write [--run-written <sha256>:<path>]...');
  const writes=new Map<string,string>();
  for(let at=1;at<args.length;at+=2){
    const value=args[at+1],match=args[at]==='--run-written'&&value?/^([a-f0-9]{64}):(.+)$/.exec(value):null;
    if(!match||writes.has(match[2]!))throw Error('usage: rust-selector-write.ts --write [--run-written <sha256>:<path>]...');
    writes.set(match[2]!,match[1]!);
  }
  return writes;
}
runAsCommand(import.meta.url,()=>{
  recordRustSelector(process.cwd(),parseWriteArguments(process.argv.slice(2)));
});
