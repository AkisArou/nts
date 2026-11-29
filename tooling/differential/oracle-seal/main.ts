// Immutable oracle run seals. This leaf imports only Node builtins so Cargo
// test entry points can validate preparation without importing the launchers.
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
/** Image validation is shared by a run seal and its owned preparation candidate.
 * This checks immutable image identity; canonical ownership is its caller's fence. */
export function dependencyImageReady(cap:{version:number;source:string;sourceRevision:string;directory:string;seal?:DependencyRunSeal},nodeVersion=process.versions.node,inspect=liveSealIO.inspect):string{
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
export function dependencySealReady(cap:{version:number;source:string;sourceRevision:string;directory:string;ownerStep?:string|null;admission?:{kind:string;temporary?:{parent:string}};seal?:DependencyRunSeal},env:NodeJS.ProcessEnv=process.env,nodeVersion=process.versions.node,io=liveSealIO):string|null{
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
