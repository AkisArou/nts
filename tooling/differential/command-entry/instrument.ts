// Node-only step receipt protocol shared by handled and unhandled failures.
import {renameSync,writeFileSync} from 'node:fs';

export type InstrumentResult={version:1;verdict:'INSTRUMENT'|'FAIL'|'NOT RUN';kind:'memory-pressure'|'case-budget'|'hung'|'runaway'|'tooling-setup'|'tooling-cleanup'|'step-bound'|'selector-setup'|'disk-full'|'user-manager'|'completed-regression';step:string;attempt:string;reason:string;completedFailures?:number};
export class ToolingInstrumentError extends Error{
  /** user-manager: the systemd user manager did not answer (gate/user-manager.ts). */
  readonly kind:'tooling-setup'|'tooling-cleanup'|'disk-full'|'user-manager';
  constructor(kind:ToolingInstrumentError['kind'],reason:string,options?:ErrorOptions){super(reason,options);this.kind=kind;this.name='ToolingInstrumentError';}
}

/** The strerror text a process prints for ENOSPC: libc's "No space left on
 * device" (libuv's is lower case) and Rust's "(os error 28)". The bare token
 * "ENOSPC" is not evidence: test names and assertion text carry it. */
const ENOSPC_TEXT=/no space left on device|\(os error 28\)/i;
/** ENOSPC as its owner reports it: the errno of a failed call (an error and
 * its causes), or, given the failing process's own error output as a string,
 * the strerror text it prints (ENOSPC_TEXT). */
export function diskFull(evidence:unknown):boolean{
  if(typeof evidence==='string')return ENOSPC_TEXT.test(evidence);
  if(!evidence||typeof evidence!=='object')return false;
  // An error is classified by its structure, never by its message: a
  // message can quote another process's output.
  const error=evidence as {code?:unknown;errno?:unknown;cause?:unknown;errors?:unknown};
  if(error.code==='ENOSPC'||error.errno===-28)return true;
  return typeof error.cause==='object'&&diskFull(error.cause)||Array.isArray(error.errors)&&error.errors.some(row=>typeof row==='object'&&diskFull(row));
}
/** A disk-full instrument known only from a step's own output, with no errno
 * behind it (step-result.ts's diskFullFromOutput): the verdict it failed
 * with, which every owner gives it once its one retry is spent (the landing)
 * or which it takes at once where a red is measured again before any verdict
 * acts on it (the full check). Any other row: undefined. */
export function textOnlyDiskFull(instrument:unknown):{verdict:'FAIL';reason:string}|undefined{
  if(!instrument||typeof instrument!=='object')return;
  const row=instrument as {kind?:unknown;evidence?:unknown;failed?:{verdict?:unknown;reason?:unknown}};
  if(row.kind!=='disk-full'||row.evidence!=='output'||row.failed?.verdict!=='FAIL'||typeof row.failed.reason!=='string')return;
  return {verdict:'FAIL',reason:row.failed.reason};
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
  if(error.kind!=='tooling-setup'&&error.kind!=='tooling-cleanup'&&error.kind!=='disk-full'&&error.kind!=='user-manager')throw Error('invalid tooling instrument kind');
  publishInstrumentResult({version:1,verdict:'INSTRUMENT',kind:error.kind,step:env.NTS_GATE_STEP??'',attempt:env.NTS_GATE_STEP_ATTEMPT??'',reason:error.message},env);
}
