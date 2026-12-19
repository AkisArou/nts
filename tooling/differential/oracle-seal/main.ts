// Immutable oracle run seals. This leaf imports only Node builtins so Cargo
// test entry points can validate preparation without importing the launchers.
import {createHash} from 'node:crypto';
import {appendFileSync,lstatSync} from 'node:fs';
import {dirname,isAbsolute,join} from 'node:path';

export const ENVIRONMENT_CONTEXT='NTS_GATE_ENV_CONTEXT';
/** A canonical parent pins this read-only record after complete validation. */
export type DependencySealIdentity={dev:string;ino:string;uid:string;mode:string;nlink:string;size:string;mtimeNs:string;ctimeNs:string};
export type DependencyRunSeal={version:2;source:string;sourceRevision:string;nodeVersion:string;record:string;readySha256:string;semanticSha256:string;identity:DependencySealIdentity};
export const DEPENDENCY_SEAL_FIELDS=['dev','ino','uid','mode','nlink','size','mtimeNs','ctimeNs'] as const;
export type DependencySealFile={file:boolean}&Record<typeof DEPENDENCY_SEAL_FIELDS[number],bigint>;
export type DependencySealIO={
  inspect(file:string):DependencySealFile;
  now():number;
  append(file:string,text:string):void;
};
export const liveSealIO:DependencySealIO={
  inspect(file){const info=lstatSync(file,{bigint:true});return {...info,file:info.isFile()};},
  now:()=>performance.now(),
  append:appendFileSync,
};
export function dependencySealIdentity(file:string,inspect=liveSealIO.inspect):DependencySealIdentity{
  const info=inspect(file);
  if(!info.file||info.nlink!==1n||(info.mode&0o222n)!==0n)throw dependencySealError(file);
  return Object.fromEntries(DEPENDENCY_SEAL_FIELDS.map(key=>[key,String(info[key])])) as DependencySealIdentity;
}
export function dependencySealError(record:string):Error&{code:string}{
  return Object.assign(new Error('oracle dependency seal changed: '+record),{code:'NTS_ORACLE_SEAL_CHANGED'});
}
/** Only exact owned canonical handoffs can carry a run seal. */
export function ownsDependencyRun(cap:{seal?:DependencyRunSeal},env:NodeJS.ProcessEnv,required=false):boolean{
  if(!required&&!cap.seal)return false;
  const raw=env.NTS_ORACLE_DEPENDENCIES,declared=env.NTS_GATE_ENV_CONTEXT;
  if(!declared){if(required)throw dependencySealError(cap.seal?.record??'missing canonical run');return false;}
  try{
    const context=JSON.parse(declared);
    if(!raw||JSON.stringify(cap)!==raw||context.report?.version!==1||context.owned?.NTS_ORACLE_DEPENDENCIES!==raw||context.report.host?.NTS_ORACLE_DEPENDENCIES!==raw)throw Error('invalid owned handoff');
    return true;
  }catch{throw dependencySealError(cap.seal?.record??'invalid canonical handoff');}
}
/** Every field of an oracle dependency capability (oracle-dependencies.ts's
 * DependencyCapability), classified once. An image field decides what a
 * captured snapshot's Node runs, so the snapshot binds it. An attribution field
 * is run-local ownership or telemetry, which the gate rewrites without changing
 * the image, so a snapshot never binds it: one snapshot then serves every step
 * of its run (a program-oracles capture, a jvm window replay). A field this
 * table does not name refuses by name rather than being bound or dropped. */
export const DEPENDENCY_CAPABILITY_FIELDS={
  version:'image',
  source:'image',
  sourceRevision:'image',
  lockfileSha256:'image',
  helperSha256:'image',
  producerSha256:'image',
  // Where the image's tree is: the snapshot's dependency root.
  directory:'image',
  // The pinned ready record, its stat identity and the image's semantic hash.
  seal:'image',
  // An unsealed capability's borrowed image, itself projected the same way.
  parentImage:'image',
  // The step its telemetry rows name; oracleStepEnvironment rewrites it per step.
  ownerStep:'attribution',
  // Whose run temporary holds the telemetry ledger and owns cleanup (kind and
  // temporary.parent). A nested gate environment recomputes it from its own
  // context (canonical-environment.ts gateEnvironment); the image is directory's.
  admission:'attribution',
  // The run temporary and home a capture's scratch belongs to, not the image.
  temporary:'attribution',
} as const;
export type DependencyCapabilityField=keyof typeof DEPENDENCY_CAPABILITY_FIELDS;
type DependencyImageField={[K in DependencyCapabilityField]:typeof DEPENDENCY_CAPABILITY_FIELDS[K] extends 'image'?K:never}[DependencyCapabilityField];
/** True when two key sets are the same: a type a classified shape is checked with. */
export type SameKeys<A,B>=[A] extends [B]?[B] extends [A]?true:false:false;
/** A capability's image fields, the ones a snapshot binds. */
export type DependencyCaptureImage={version:number;source:string;sourceRevision:string;lockfileSha256:string;helperSha256:string;producerSha256:string;directory:string;seal?:DependencyRunSeal;parentImage?:unknown};
true satisfies SameKeys<keyof DependencyCaptureImage,DependencyImageField>;
const canonicalJson=(value:unknown):string=>value&&typeof value==='object'&&!Array.isArray(value)
  ?'{'+Object.keys(value).sort().map(key=>JSON.stringify(key)+':'+canonicalJson((value as Record<string,unknown>)[key])).join(',')+'}'
  :Array.isArray(value)?'['+value.map(canonicalJson).join(',')+']':JSON.stringify(value);
/** The image fields of a capability, refusing a field the classification does not name. */
export function dependencyCaptureImage(cap:unknown):Partial<DependencyCaptureImage>{
  if(!cap||typeof cap!=='object'||Array.isArray(cap))throw Error('oracle dependency capability is not an object');
  const image:Record<string,unknown>={};
  for(const [field,value] of Object.entries(cap)){
    if(!Object.hasOwn(DEPENDENCY_CAPABILITY_FIELDS,field))throw Error('oracle dependency capability field is not classified as image or attribution: '+field);
    if(DEPENDENCY_CAPABILITY_FIELDS[field as DependencyCapabilityField]==='image')image[field]=field==='parentImage'&&value!==undefined?dependencyCaptureImage(value):value;
  }
  return image as Partial<DependencyCaptureImage>;
}
/** What a captured snapshot binds of the capability it was captured under
 * (NTS_ORACLE_DEPENDENCIES, absent when none): the SHA-256 of its image
 * fields' canonical JSON, so a snapshot loads under any attribution. */
export function dependencyCaptureIdentity(raw:string|undefined):string{
  const text=raw===undefined||raw===''?'':canonicalJson(dependencyCaptureImage(JSON.parse(raw)));
  return createHash('sha256').update(text).digest('hex');
}
/** Image validation is shared by a run seal and its owned preparation candidate.
 * This checks immutable image identity; canonical ownership is its caller's fence. */
export function dependencyImageReady(cap:Pick<DependencyCaptureImage,'version'|'source'|'sourceRevision'|'directory'|'seal'>,nodeVersion=process.versions.node,inspect=liveSealIO.inspect):string{
  const seal=cap.seal,record=join(cap.directory,'node-'+nodeVersion,'ready.json');
  if(!seal)throw dependencySealError(record);
  if(seal.version!==2){const error=dependencySealError(record);error.message='unsupported oracle dependency seal version '+String(seal.version)+'; expected 2: '+record;throw error;}
  const identity=seal.identity;
  if(cap.version!==1||typeof seal.source!=='string'||!isAbsolute(seal.source)||seal.source!==cap.source||
     typeof seal.sourceRevision!=='string'||!/^[0-9a-f]{40}$/.test(seal.sourceRevision)||seal.sourceRevision!==cap.sourceRevision||
     seal.record!==record||seal.nodeVersion!==nodeVersion||!isAbsolute(cap.directory)||
     !/^26\.\d+\.\d+$/.test(nodeVersion)||!identity||Object.keys(identity).sort().join(',')!==[...DEPENDENCY_SEAL_FIELDS].sort().join(',')||
     DEPENDENCY_SEAL_FIELDS.some(key=>typeof identity[key]!=='string'||!/^\d+$/.test(identity[key]))||
     !/^[0-9a-f]{64}$/.test(seal.readySha256)||!/^[0-9a-f]{64}$/.test(seal.semanticSha256))throw dependencySealError(record);
  try{const actual=dependencySealIdentity(record,inspect);if(DEPENDENCY_SEAL_FIELDS.some(key=>actual[key]!==identity[key]))throw dependencySealError(record);}
  catch{throw dependencySealError(record);}
  return record;
}
/** One lstat and compare; no source, package, Git or helper-process work. */
export function dependencySealReady(cap:Parameters<typeof dependencyImageReady>[0]&{ownerStep?:string|null;admission?:{kind:string;temporary?:{parent:string}}},env:NodeJS.ProcessEnv=process.env,nodeVersion=process.versions.node,io=liveSealIO):string|null{
  if(!ownsDependencyRun(cap,env))return null;
  const began=io.now(),record=dependencyImageReady(cap,nodeVersion,io.inspect);
  // Telemetry never changes product authority and never fsyncs a hit.
  try{
    const root=cap.admission?.kind==='gate'?cap.admission.temporary?.parent:cap.directory;
    if(root)io.append(join(root,'oracle-dependency-calls.jsonl'),JSON.stringify({version:1,step:cap.ownerStep??null,nodeVersion,directory:dirname(record),mode:'hit',sealed:true,helperProcess:false,wallMs:io.now()-began,pnpmSelectionCommands:0})+'\n');
  }catch{}
  return record;
}

/** A gate step that declares no oracle use (its step-table row is treeOnly)
 * hands its commands a context naming it; every oracle entry refuses there,
 * so an undeclared use fails by the step's name and never runs unsealed. */
export function refuseDeclinedOracle(env:NodeJS.ProcessEnv):void{
  let step:unknown;
  try{step=(JSON.parse(env[ENVIRONMENT_CONTEXT]??'null') as {oracleDeclined?:unknown}|null)?.oracleDeclined;}catch{return;/* the callers' own validation names it */}
  if(step===undefined)return;
  throw Object.assign(new Error('gate step '+String(step)+' is treeOnly in tooling/gate/step-table.mjs, which declares that it uses no oracle, but it started an oracle run'),{code:'NTS_ORACLE_UNDECLARED'});
}

/** A supplied run must already own the complete pinned oracle services. */
export function assertSealedOracleRun(env:NodeJS.ProcessEnv,platform=process.platform,nodeVersion=process.versions.node,io=liveSealIO):void{
  refuseDeclinedOracle(env);
  const raw=env.NTS_ORACLE_DEPENDENCIES;
  let cap:Parameters<typeof dependencySealReady>[0]|undefined,context:{resolutionOwner?:unknown}|null=null;
  try{
    cap=raw?JSON.parse(raw) as Parameters<typeof dependencySealReady>[0]:undefined;
    context=JSON.parse(env[ENVIRONMENT_CONTEXT]??'null') as {resolutionOwner?:unknown}|null;
  }catch{/* named setup refusal below */}
  if(!cap?.seal||platform==='linux'&&!context?.resolutionOwner)
    throw Error('supplied gate environment is not sealed for oracle runs; seal it with sealOracleRun');
  ownsDependencyRun(cap,env,true);dependencySealReady(cap,env,nodeVersion,io);
}
