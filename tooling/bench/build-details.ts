import {readBuildUsage,type BuildUsage} from '../gate/build-usage.ts';
import type {ChildUsage} from '../gate/child-usage.ts';

export type BuildStage={kind:'external';column:string;phase:string;receipt:BuildUsage}
  |{kind:'thread';column:string;phase:string;cpu_s:number;basis:'getrusage-RUSAGE_THREAD-v1; shared checker CPU excluded';complete:boolean};
export type BuildDetails={version:1;stages:BuildStage[]};
/** What a run record retains of a stage: what the report says of it, without its command. */
export type RetainedStage={kind:'external';column:string;phase:string;
    receipt:{waited:Pick<ChildUsage,'user_s'|'sys_s'>|null}&Pick<BuildUsage,'status'|'reason'|'unavailable'|'sampledAtBound'>}
  |Extract<BuildStage,{kind:'thread'}>;
export type RetainedBuilds={version:1;stages:RetainedStage[]};
/** The owner of a stage every column of a row shares rather than one column's: the
 * program's one capture, which each column's preparation reads (main.rs `ROW_STAGE`). */
export const ROW_STAGE='program';
/** Whether a stage's owner is one of the run's columns or the row itself. */
export function knownOwner(stage:RetainedStage,columns:readonly string[]):boolean{
  return stage.column===ROW_STAGE?!columns.includes(ROW_STAGE):columns.includes(stage.column);
}

export function readBuildDetails(value:unknown):BuildDetails{
  const row=value as BuildDetails;
  if(!row||row.version!==1||!Array.isArray(row.stages))throw Error('invalid benchmark build details');
  return {version:1,stages:row.stages.map(stage=>{
    if(!stage||typeof stage.column!=='string'||!stage.column||typeof stage.phase!=='string'||!stage.phase)throw Error('invalid benchmark build stage');
    if(stage.kind==='external')return {...stage,receipt:readBuildUsage(stage.receipt)};
    if(stage.kind!=='thread'||stage.basis!=='getrusage-RUSAGE_THREAD-v1; shared checker CPU excluded'
      ||typeof stage.complete!=='boolean'||!Number.isFinite(stage.cpu_s)||stage.cpu_s<0)throw Error('invalid benchmark thread CPU');
    return {...stage};
  })};
}

export function retainBuilds(details:BuildDetails):RetainedBuilds{
  return {version:1,stages:details.stages.map((stage):RetainedStage=>{
    if(stage.kind==='thread')return stage;
    const {waited,unavailable,sampledAtBound,reason,status}=stage.receipt;
    return {kind:'external',column:stage.column,phase:stage.phase,
      receipt:{status,reason,waited:waited&&{user_s:waited.user_s,sys_s:waited.sys_s},unavailable,sampledAtBound}};
  })};
}

const nonnegative=(value:unknown):value is number=>typeof value==='number'&&Number.isFinite(value)&&value>=0;
const reasonOrNull=(value:unknown):boolean=>value===null||typeof value==='string'&&value.length>0;
export function readRetainedBuilds(value:unknown):RetainedBuilds{
  const row=value as RetainedBuilds;
  if(!row||row.version!==1||!Array.isArray(row.stages))throw Error('invalid retained build details');
  return {version:1,stages:row.stages.map(stage=>{
    if(stage?.kind!=='external')return readBuildDetails({version:1,stages:[stage]}).stages[0]!;
    const receipt=stage.receipt,sample=receipt?.sampledAtBound;
    if(!stage.column||typeof stage.column!=='string'||!stage.phase||typeof stage.phase!=='string'||!receipt
      ||!Number.isSafeInteger(receipt.status)||!reasonOrNull(receipt.reason)||!reasonOrNull(receipt.unavailable)
      ||(receipt.waited===null)!==(receipt.unavailable!==null)
      ||!(receipt.waited===null||nonnegative(receipt.waited?.user_s)&&nonnegative(receipt.waited.sys_s))
      ||!(sample===null||Number.isSafeInteger(sample?.pid)&&nonnegative(sample.cpu_s)))throw Error('invalid retained build stage');
    return stage;
  })};
}

export function describeBuilds(details:RetainedBuilds):string[]{
  return details.stages.map(stage=>{
    const lead=(stage.column===ROW_STAGE?'program (shared by every column)':stage.column)+', '+stage.phase+': ';
    if(stage.kind==='thread')return lead+stage.cpu_s.toFixed(6)+' CPU s (RUSAGE_THREAD; shared checker CPU excluded)'+(stage.complete?'':' [failed]');
    const r=stage.receipt,u=r.waited;
    return lead+(u?(u.user_s+u.sys_s).toFixed(6)+' CPU s (wait4; user '+u.user_s.toFixed(6)+', system '+u.sys_s.toFixed(6)+', includes waited descendants)'
      :'final waited CPU unavailable: '+r.unavailable)+(r.sampledAtBound?'; '+r.sampledAtBound.cpu_s.toFixed(3)+' CPU s sampled at bound (process '+r.sampledAtBound.pid+')':'')
      +(r.reason?'; '+r.reason:'')+'; status '+r.status;
  });
}
