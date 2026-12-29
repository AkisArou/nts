// Replay the original typed facts. Existence/stat never acquires bytes, and a
// byte copier cannot silently certify source timestamps on a copied object.
import {isAbsolute,join,relative,resolve,sep} from 'node:path';
import {captureToolchain,toolchainDescriptor,toolchainFact,type Capture} from '../differential/oracle-toolchain.ts';
import {OracleFilesystem,readHostObservation,validateHostObservations} from '../differential/oracle-filesystem.ts';
import {readdirSync} from 'node:fs';
import {sameOracleObservation,type HostObservation} from '../differential/oracle-runtime.ts';
import type {InputSnapshot,ReaderObservation} from './module-closure.ts';
import {metadataParents} from './reader-metadata.ts';
import {generatedProjectFact} from './generated-project.ts';
import {projectEnvironmentFact} from './project-environment.ts';
import {projectDependencies} from './project-dependencies.ts';
import {projectDiscoveryOwner} from './project-discovery.ts';

/** The original callback remains unchanged. Additional real observations
 * retain alias text, intermediate presence/kind and followed target identity.
 * Metadata callbacks derive no content reads. */
export function readerObservationCapture(root:string){
  let cause:{kind:HostObservation['kind'];path:string}|undefined;
  let acquisitionOnly=false,closed=false;
  const causes=new Map<string,Map<string,NonNullable<typeof cause>>>();
  const only=new Map<string,boolean>(),sourceCauses=new Map<string,NonNullable<typeof cause>>(),files=new Set<string>();
  let addedFiles:string[]=[];
  const filesystem=new OracleFilesystem(row=>{
    if(!cause)throw Error('reader identity observation has no callback provenance');
    const key=JSON.stringify([row.kind,row.path]),values=causes.get(key)??new Map();
    values.set(JSON.stringify(cause),cause);causes.set(key,values);
    only.set(key,(only.get(key)??true)&&acquisitionOnly);
    if(row.kind==='file'&&row.value!==null&&!files.has(row.path)){files.add(row.path);addedFiles.push(row.path);}
  });
  return {add(rows:readonly HostObservation[],matchingEntries:ReadonlySet<string>=new Set()):string[]{
  if(closed)throw Error('reader observation capture is closed');
  addedFiles=[];
  for(const row of rows){
    const key=JSON.stringify([row.kind,row.path]);
    cause=sourceCauses.get(key);if(!cause){cause={kind:row.kind,path:row.path};sourceCauses.set(key,cause);}
    acquisitionOnly=row.kind==='entries'&&matchingEntries.has(row.path);filesystem.merge([row]);
    const follow=!['readlink','runtimeKind'].includes(row.kind),physical=filesystem.inputIdentity(row.path,root,follow).path;
    if(physical!==row.path){
      switch(row.kind){
        case 'file':filesystem.readBytes(physical);break;
        case 'stat':filesystem.stat(physical);break;
        case 'fileExists':filesystem.fileExists(physical);break;
        case 'directoryExists':filesystem.directoryExists(physical);break;
        case 'entries':filesystem.getAccessibleEntries(physical);break;
        case 'runtimeEntries':filesystem.runtimeEntries(physical);break;
        case 'runtimeKind':filesystem.runtimeKind(physical);break;
        case 'readlink':filesystem.readlink(physical);break;
        case 'realpath':filesystem.fileExists(physical);filesystem.directoryExists(physical);break;
      }
    }
    if(row.kind==='entries'){
      let names:string[];
      try{names=readdirSync(row.path);}catch(error){if(!['ENOENT','ENOTDIR'].includes((error as NodeJS.ErrnoException).code??''))throw error;names=[];}
      for(const name of names){
        const child=join(row.path,name),target=filesystem.inputIdentity(child,root).path;
        if(target!==child){filesystem.fileExists(target);filesystem.directoryExists(target);}
      }
    }
  }
  return addedFiles;
  },finish():Pick<ReaderObservation,'observation'|'causes'|'observationOnly'>[]{
    if(closed)throw Error('reader observation capture is closed');closed=true;
    return filesystem.captured().map(observation=>{
      const key=JSON.stringify([observation.kind,observation.path]);
      return {observation:structuredClone(observation),causes:[...causes.get(key)!.entries()].sort(([a],[b])=>a<b?-1:a>b?1:0).map(([,cause])=>cause),...(only.get(key)?{observationOnly:true as const}:{})};
    });
  }};
}
/** A standalone transaction uses the same owner as a snapshot's Programs. */
export function captureReaderObservations(root:string,rows:readonly HostObservation[]):Pick<ReaderObservation,'observation'|'causes'>[]{
  const capture=readerObservationCapture(root);capture.add(rows);return capture.finish();
}

export type CapturedReaderObservation=Omit<ReaderObservation,'reader'|'context'|'protocol'>;
/** One reader/context's snapshot transaction. Identical authority can share
 * an answer; another descriptor must still pass its own validator. */
export function projectObservationCapture(root:string){
  const capture=readerObservationCapture(root),facts=new Map<string,CapturedReaderObservation>();
  const descriptors=new Map<string,object>(),identities=new WeakMap<object,{key:string;value:object}>();
  const causes=new Map<string,ReaderObservation['causes'][number]>();
  const causeMembers=new Map<CapturedReaderObservation,Set<ReaderObservation['causes'][number]>>();
  let closed=false;
  function descriptor<T extends object>(input:T):{key:string;value:T}{
    const previous=identities.get(input);if(previous)return previous as {key:string;value:T};
    const key=JSON.stringify(input),value=descriptors.get(key)??structuredClone(input),entry={key,value};
    descriptors.set(key,value);identities.set(input,entry);return entry as {key:string;value:T};
  }
  function merge(row:CapturedReaderObservation):void{
    const capability=row.capability?descriptor(row.capability):undefined,environment=row.environment?descriptor(row.environment):undefined,dependency=row.dependency?descriptor(row.dependency):undefined;
    const key=JSON.stringify([row.observation.kind,row.observation.path,capability?.key,environment?.key,dependency?.key,!!row.selectorOnly]);
    let retained=facts.get(key);
    if(retained){
      if(!sameOracleObservation(retained.observation.value,row.observation.value))throw Error('project observation changed during capture: '+row.observation.kind+' '+row.observation.path);
    }else{
      retained={observation:structuredClone(row.observation),causes:[],...(capability?{capability:capability.value}:{}),...(environment?{environment:environment.value}:{}),...(dependency?{dependency:dependency.value}:{}),...(row.selectorOnly?{selectorOnly:true as const}:{}),...(row.observationOnly?{observationOnly:true as const}:{})};
      facts.set(key,retained);causeMembers.set(retained,new Set());
    }
    const members=causeMembers.get(retained)!;
    for(const cause of row.causes){
      const key=JSON.stringify(cause);let shared=causes.get(key);if(!shared){shared={...cause};causes.set(key,shared);}
      if(!members.has(shared)){members.add(shared);retained.causes.push(shared);}
    }
    if(!row.observationOnly)delete retained.observationOnly;
  }
  return {add(rows:readonly HostObservation[],matchingEntries?:ReadonlySet<string>):string[]{
    if(closed)throw Error('project observation capture is closed');return capture.add(rows,matchingEntries);
  },merge(rows:readonly CapturedReaderObservation[]):string[]{
    if(closed)throw Error('project observation capture is closed');
    for(const row of rows)merge(row);
    return rows.flatMap(row=>row.observation.kind==='file'&&row.observation.value!==null?[row.observation.path]:[]);
  },retain(row:CapturedReaderObservation):void{
    if(closed)throw Error('project observation capture is closed');
    if(!row.capability&&!row.environment&&!row.dependency&&!row.selectorOnly)throw Error('typed project observation needs its authority');
    merge(row);
  },finish():CapturedReaderObservation[]{
    if(closed)throw Error('project observation capture is closed');
    for(const row of capture.finish())merge(row);
    closed=true;
    for(const row of facts.values())row.causes.sort((a,b)=>{const x=JSON.stringify(a),y=JSON.stringify(b);return x<y?-1:x>y?1:0;});
    return [...facts].sort(([a],[b])=>a<b?-1:a>b?1:0).map(([,row])=>row);
  }};
}

function nameIn(root:string,path:string):string{
  const name=relative(root,path);
  if(name==='..'||name.startsWith('..'+sep)||isAbsolute(name))throw Error('reader observation needs an external capability: '+path);
  return name.split(sep).join('/');
}
/** Capability replay stays at the authenticated installed paths. It never
 * maps a package fact into a copied root or substitutes private source bytes. */
type ReplayObservation=Pick<ReaderObservation,'protocol'|'observation'|'capability'|'environment'|'dependency'>;
type ReplayProjectMatch=Pick<InputSnapshot['projectMatches'][number],'request'|'files'|'reader'>;

function derivedReaderValidator(source?:string){
  const captures=new Map<string,Capture>();
  const dependencies=new Map<string,ReturnType<typeof projectDependencies>>();
  return (row:ReplayObservation):boolean=>{
    if(row.dependency){
      const descriptor=row.dependency;
      if(row.protocol!=='project'||descriptor.kind!=='installed-project-dependency'||source!==undefined&&descriptor.source!==resolve(source))throw Error('installed project dependency has no declared source');
      const key=JSON.stringify([descriptor.source,descriptor.catalog]);
      let current=dependencies.get(key);if(!current){current=projectDependencies(descriptor.source,descriptor.catalog);dependencies.set(key,current);}
      if(current.state!=='current')throw Error('installed project dependency catalog is pending: '+current.reason);
      const actual=current.match(row.observation);
      if(!actual||JSON.stringify(actual)!==JSON.stringify(descriptor))throw Error('installed project dependency identity changed: '+row.observation.path);
      validateHostObservations([row.observation]);return true;
    }
    if(row.environment){
      if(row.protocol!=='project'||source!==undefined&&row.environment.source!==resolve(source)||!projectEnvironmentFact(row.environment,row.observation))throw Error('reader project host absence has no declared Program provenance: '+row.observation.path);
      if(readHostObservation('runtimeKind',row.observation.path)!==null)throw Error('reader project host absence is now present: '+row.observation.path);
      validateHostObservations([row.observation]);return true;
    }
    if(!row.capability)return false;
    const descriptor=row.capability;
    if(descriptor.kind==='generated-project'){
      if(!generatedProjectFact(descriptor,row.observation))throw Error('generated project fact does not match its prepared recipe: '+row.observation.path);
      return true;
    }
    if(descriptor.kind!=='typescript-sdk')throw Error('unknown installed reader capability');
    let capture=captures.get(descriptor.root);
    if(!capture){capture=captureToolchain(descriptor.root);captures.set(descriptor.root,capture);}
    if(JSON.stringify(toolchainDescriptor(capture))!==JSON.stringify(descriptor)||!toolchainFact(capture,row.observation))
      throw Error('reader observation is not an authenticated installed SDK fact: '+row.observation.path);
    validateHostObservations([row.observation]);return true;
  };
}
/** A batch retains replay answers and authority, not the snapshots or callback
 * provenance which its consumer has already projected. Answers are compared at
 * acquisition and replayed only after the complete synchronous body has ended. */
export function readerBatchValidation(source:string){
  const facts=new Map<string,{observation:HostObservation;answer:string;ordinary:boolean}>();
  const authorityKeys=new WeakMap<object,string>();
  const authorities=new Map<string,{descriptor:Pick<ReplayObservation,'capability'|'environment'|'dependency'>;
    rows:Map<string,{protocol:ReplayObservation['protocol'];key:string}>}>();
  const projects=new Map<string,{row:ReplayProjectMatch;answer:string}>();
  let closed=false;
  const open=()=>{if(closed)throw Error('reader batch validation is closed');};
  return {add(snapshot:Pick<InputSnapshot,'observations'|'projectMatches'>):void{
    open();
    for(const row of snapshot.observations){
      const key=JSON.stringify([row.observation.kind,row.observation.path]),answer=JSON.stringify(row.observation.value);
      const authority=row.dependency??row.environment??row.capability,previous=facts.get(key);
      if(previous){
        if(previous.answer!==answer)throw Error('reader batch observation changed during discovery: '+row.observation.kind+' '+row.observation.path);
        if(!authority)previous.ordinary=true;
      }else facts.set(key,{observation:row.observation,answer,ordinary:!authority});
      if(!authority)continue;
      let identity=authorityKeys.get(authority);
      if(identity===undefined){identity=JSON.stringify(authority);authorityKeys.set(authority,identity);}
      let retained=authorities.get(identity);
      if(!retained){
        retained={descriptor:structuredClone({...(row.capability?{capability:row.capability}:{}),...(row.environment?{environment:row.environment}:{}),...(row.dependency?{dependency:row.dependency}:{})}),rows:new Map()};
        authorities.set(identity,retained);
      }
      const subject=JSON.stringify([row.protocol,key]);
      if(!retained.rows.has(subject))retained.rows.set(subject,{protocol:row.protocol,key});
    }
    for(const match of snapshot.projectMatches){
      const key=JSON.stringify(match.request),answer=JSON.stringify(match.files),previous=projects.get(key);
      if(previous){if(previous.answer!==answer)throw Error('project discovery changed during capture: '+match.request.path);}
      else projects.set(key,{row:{reader:match.reader,request:structuredClone(match.request),files:[...match.files]},answer});
    }
  },validate():void{
    open();
    const installed=derivedReaderValidator();
    for(const [key,fact]of facts){
      const {kind,path,value}=fact.observation;
      if(JSON.stringify([kind,path])!==key||JSON.stringify(value)!==fact.answer)
        throw Error('reader batch observation changed during discovery: '+kind+' '+path);
      // Read the captured value again only after the body closes, including
      // accessor-based phase controls, then detach it before any replay.
      fact.observation={kind,path,value:JSON.parse(fact.answer) as HostObservation['value']};
    }
    for(const fact of facts.values())if(fact.ordinary)validateHostObservations([fact.observation]);
    for(const {descriptor,rows}of authorities.values())for(const {key,protocol}of rows.values())
      installed({observation:facts.get(key)!.observation,protocol,...descriptor});
    validateProjectMatches([...projects.values()].map(({row})=>row),source);
  },close():void{
    closed=true;facts.clear();authorities.clear();projects.clear();
  }};
}
/** Returning full snapshots remains supported; replay uses the same bounded
 * transaction as projecting consumers and never borrows another row's authority. */
export function validateReaderBatchObservations(snapshots:readonly InputSnapshot[],source:string):void{
  const validation=readerBatchValidation(source);
  try{for(const snapshot of snapshots)validation.add(snapshot);validation.validate();}
  finally{validation.close();}
}
/** Matching is replayed by the pinned parser; raw acquisition facts above
 * still guard races and grant no cross-tree selection meaning. */
function validateProjectMatches(matches:readonly ReplayProjectMatch[],source:string):void{
  if(!matches.length)return;
  const owner=projectDiscoveryOwner(source),seen=new Map<string,string>();
  try{for(const match of matches){
    const key=JSON.stringify(match.request),expected=JSON.stringify(match.files),previous=seen.get(key);
    if(previous!==undefined){if(previous!==expected)throw Error('project discovery changed during capture: '+match.request.path);continue;}
    seen.set(key,expected);
    if(JSON.stringify(owner.read(match.request).files)!==expected)throw Error('project discovery matched files changed: '+match.request.path+' ('+match.reader+')');
  }}finally{owner.close();}
}
/** ENOTDIR is an exact negative, witnessed by this callback's own regular
 * blocking component. It grants neither leaf bytes nor alias authority. */
function blockedReaderNegative(snapshot:InputSnapshot,row:ReaderObservation,source:string):boolean{
  const {kind,path,value}=row.observation;
  if(!((kind==='fileExists'||kind==='directoryExists')&&value===false||(kind==='file'||kind==='stat')&&value===null))return false;
  const filesystem=new OracleFilesystem(),identity=filesystem.inputIdentity(path,source);
  if(identity.state!=='not-directory'||identity.kind!=='file'||identity.component===path
    ||filesystem.captured().some(fact=>fact.kind==='readlink'&&fact.value!==null))return false;
  const context=JSON.stringify(row.context);
  const witness=snapshot.observations.some(fact=>fact.reader===row.reader&&fact.protocol===row.protocol&&JSON.stringify(fact.context)===context
    &&fact.observation.kind==='runtimeKind'&&fact.observation.path===identity.component&&fact.observation.value==='file'
    &&fact.causes.some(cause=>cause.kind===kind&&cause.path===path));
  if(!witness)return false;
  metadataParents(source,identity.component,'reader blocking component');
  return true;
}
export function validateReaderSourceObservations(snapshot:InputSnapshot,source:string):void{
  const owned=new Set(snapshot.ownedFiles),installed=derivedReaderValidator(source);
  for(const row of snapshot.observations){
    if(installed(row))continue;
    const name=nameIn(source,row.observation.path);
    if(name!=='')try{metadataParents(source,row.observation.path,'reader observation');}
    catch(error){if(!blockedReaderNegative(snapshot,row,source))throw error;}
    if(row.observation.kind==='file'&&row.observation.value!==null&&!owned.has(name))
      throw Error('reader byte observation has no immutable owned input: '+name+' ('+row.reader+')');
    validateHostObservations([row.observation]);
  }
  validateProjectMatches(snapshot.projectMatches,source);
}

export class NonPortableReaderObservation extends Error{
  readonly reader:string;readonly protocol:ReaderObservation['protocol'];
  readonly source:HostObservation;readonly destination:HostObservation;
  readonly causes:ReaderObservation['causes'];readonly context:ReaderObservation['context'];
  constructor(row:ReaderObservation,destination:HostObservation){
    super('fixture reader observation is not portable: '+row.reader+' ['+row.protocol+'] '+row.observation.kind+' '+row.observation.path+
      '\nsource='+JSON.stringify(row.observation)+'\ndestination='+JSON.stringify(destination));
    this.reader=row.reader;this.protocol=row.protocol;this.source=structuredClone(row.observation);this.destination=structuredClone(destination);
    this.causes=structuredClone(row.causes);this.context=structuredClone(row.context);
  }
}

/** These parser/Node facts carry no data ownership. A context's namespace
 * prefix cannot substitute them, including immutable byte overlap. */
export function replayFixtureReaderObservations(snapshot:InputSnapshot,source:string,destination:string,
  fixtureEntries:ReadonlySet<string>,sourceLinks=false):void{
  source=resolve(source);destination=resolve(destination);
  const owned=new Set(snapshot.ownedFiles),installed=derivedReaderValidator(source);
  for(const row of snapshot.observations){
    if(row.context.entry!=='<entry>'&&!fixtureEntries.has(row.context.entry))continue;
    if(row.observationOnly)continue;
    if(row.dependency)throw Error('fixture requires its own authenticated installation for declared Program: '+row.reader);
    if(installed(row))continue;
    const name=nameIn(source,row.observation.path),path=join(destination,name);
    if(name!=='')metadataParents(destination,path,'fixture reader observation');
    const actual:HostObservation={kind:row.observation.kind,path,value:readHostObservation(row.observation.kind,path)};
    let expected=row.observation.value;
    if(row.observation.kind==='realpath'){
      if(typeof expected!=='string')throw Error('invalid reader realpath observation: '+row.observation.path);
      const mapped=join(destination,nameIn(source,expected));
      // Only previously checked immutable production links retain the source
      // identity. This never admits arbitrary metadata-only ancestor links.
      expected=sourceLinks&&owned.has(name)&&actual.value===expected?expected:mapped;
    }
    try{validateHostObservations([{kind:row.observation.kind,path,value:expected}],()=>actual.value);}
    catch{throw new NonPortableReaderObservation(row,actual);}
  }
  // A source's absent external owner cannot certify a different destination
  // ancestry. Replay the very same nearest-config operation for its modules.
  const ownerLookups=new Set<string>(),filesystem=new OracleFilesystem();
  for(const row of snapshot.observations){
    if(row.context.entry!=='<entry>'&&!fixtureEntries.has(row.context.entry))continue;
    for(const program of row.environment?.programs??[])for(const entry of program.ownerLookups??[])ownerLookups.add(entry);
  }
  for(const entry of ownerLookups){
    const nearest=filesystem.projectFor(filesystem.realpath(join(destination,entry)));
    if(nearest!==null)throw Error('fixture nearest-config ancestry differs for '+entry+': '+nearest);
  }
  validateProjectMatches(snapshot.projectMatches.filter(row=>row.context.entry==='<entry>'||fixtureEntries.has(row.context.entry)),destination);
}
