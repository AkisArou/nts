// Node-only step receipt protocol shared by handled and unhandled failures.
import {renameSync,writeFileSync} from 'node:fs';
import {isAbsolute,resolve} from 'node:path';

/** A disk build refusal, as answers held before statfs admission recorded it:
 * read for that history only; nothing writes one now. */
export type DiskBuildRefusal={root:string;target:string;outputs:('nts-dev'|'clippy')[]} & (
  {kind:'shortfall';shortBytes:number;freeBytes:number;floorBytes:number;buildReservedBytes:number;temporaryReservedBytes:number;intent?:never}
  |{kind:'target-fenced';intent:{token:string;root:string;pid:number;identity:string};
    shortBytes?:never;freeBytes?:never;floorBytes?:never;buildReservedBytes?:never;temporaryReservedBytes?:never});
/** A refusal describes the actual owner request, never a new allocation. */
export function readDiskBuildRefusal(value:unknown):DiskBuildRefusal{
  if(!value||typeof value!=='object'||Array.isArray(value))throw Error('invalid disk build refusal');
  // Main's version-1 receipts predate the discriminant. Accept only its
  // exact shortfall key set; malformed and unknown variants still refuse.
  const legacyKeys='buildReservedBytes,floorBytes,freeBytes,outputs,root,shortBytes,target,temporaryReservedBytes';
  const row=(Object.keys(value).sort().join(',')===legacyKeys?{...value,kind:'shortfall'}:value) as DiskBuildRefusal;
  if([row.root,row.target].some(path=>typeof path!=='string'||!isAbsolute(path)||resolve(path)!==path)
    ||!Array.isArray(row.outputs)||!row.outputs.length||new Set(row.outputs).size!==row.outputs.length||row.outputs.some(name=>name!=='nts-dev'&&name!=='clippy'))
    throw Error('invalid disk build refusal');
  if(row.kind==='shortfall'){
    if(Object.keys(row).sort().join(',')!=='buildReservedBytes,floorBytes,freeBytes,kind,outputs,root,shortBytes,target,temporaryReservedBytes'
      ||[row.shortBytes,row.freeBytes,row.floorBytes,row.buildReservedBytes,row.temporaryReservedBytes].some(bytes=>!Number.isSafeInteger(bytes)||bytes<0)
      ||row.shortBytes<=0||row.floorBytes+row.buildReservedBytes+row.temporaryReservedBytes-row.freeBytes!==row.shortBytes)
      throw Error('invalid disk build refusal: shortfall');
    return {...row,outputs:[...row.outputs]};
  }
  if(row.kind==='target-fenced'){
    const intent=row.intent;
    if(Object.keys(row).sort().join(',')!=='intent,kind,outputs,root,target'||!intent||typeof intent!=='object'
      ||Object.keys(intent).sort().join(',')!=='identity,pid,root,token'
      ||typeof intent.token!=='string'||!intent.token||typeof intent.identity!=='string'||!intent.identity
      ||!Number.isSafeInteger(intent.pid)||intent.pid<=0||typeof intent.root!=='string'||!isAbsolute(intent.root)||resolve(intent.root)!==intent.root
      ||!(row.target===intent.root||row.target.startsWith(intent.root+'/')||intent.root.startsWith(row.target+'/')))
      throw Error('invalid disk build refusal: target-fenced');
    return {...row,outputs:[...row.outputs],intent:{...intent}};
  }
  throw Error('unsupported disk build refusal variant: '+JSON.stringify((row as {kind?:unknown}).kind));
}
export function describeDiskBuildRefusal(value:DiskBuildRefusal):string{
  const disk=readDiskBuildRefusal(value);
  if(disk.kind==='target-fenced')return `target-fenced: ${disk.target}; intent ${disk.intent.token} on ${disk.intent.root}; holder pid ${disk.intent.pid}, birth ${disk.intent.identity}`;
  return `shortfall: ${disk.target} needs ${disk.shortBytes} more bytes above the ${disk.floorBytes/2**30} GiB floor and active build promises (${disk.buildReservedBytes} build bytes, ${disk.temporaryReservedBytes} temporary bytes; ${disk.freeBytes} free bytes)`;
}
export type InstrumentResult={version:1;verdict:'INSTRUMENT'|'FAIL'|'NOT RUN';kind:'memory-pressure'|'case-budget'|'hung'|'runaway'|'tooling-setup'|'tooling-cleanup'|'step-bound'|'selector-setup'|'disk-capacity'|'disk-full';step:string;attempt:string;reason:string;completedFailures?:number;disk?:DiskBuildRefusal};
export class ToolingInstrumentError extends Error{
  readonly kind:'tooling-setup'|'tooling-cleanup'|'disk-full';
  constructor(kind:ToolingInstrumentError['kind'],reason:string,options?:ErrorOptions){super(reason,options);this.kind=kind;this.name='ToolingInstrumentError';}
}

/** ENOSPC as its owner reports it: the errno of a failed call (an error and
 * its causes), or, given the failing process's own error output as a string,
 * the strerror text it prints ("No space left on device", Rust's "os error
 * 28"). */
export function diskFull(evidence:unknown):boolean{
  if(typeof evidence==='string')return /\bENOSPC\b|No space left on device|\(os error 28\)/.test(evidence);
  if(!evidence||typeof evidence!=='object')return false;
  // An error is classified by its structure, never by its message: a
  // message can quote another process's output.
  const error=evidence as {code?:unknown;errno?:unknown;cause?:unknown;errors?:unknown};
  if(error.code==='ENOSPC'||error.errno===-28)return true;
  return typeof error.cause==='object'&&diskFull(error.cause)||Array.isArray(error.errors)&&error.errors.some(row=>typeof row==='object'&&diskFull(row));
}
/** A command that failed because its disk was full: infrastructure, retried
 * once its filesystem admits again (step-result.ts). */
export class DiskFullError extends ToolingInstrumentError{
  constructor(cause:unknown){super('disk-full','disk full (ENOSPC): '+(cause instanceof Error?cause.message:String(cause)),{cause});this.name='DiskFullError';}
}
export function publishInstrumentResult(result:InstrumentResult,env:NodeJS.ProcessEnv):void{
  const path=env.NTS_GATE_STEP_RESULT;if(!path||!result.step||!result.attempt)return;
  const temporary=`${path}.${process.pid}`;writeFileSync(temporary,JSON.stringify(result)+'\n');renameSync(temporary,path);
}
export function publishToolingFailure(error:ToolingInstrumentError,env:NodeJS.ProcessEnv=process.env):void{
  if(error.kind!=='tooling-setup'&&error.kind!=='tooling-cleanup'&&error.kind!=='disk-full')throw Error('invalid tooling instrument kind');
  publishInstrumentResult({version:1,verdict:'INSTRUMENT',kind:error.kind,step:env.NTS_GATE_STEP??'',attempt:env.NTS_GATE_STEP_ATTEMPT??'',reason:error.message},env);
}
