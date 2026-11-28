import {isDeepStrictEqual} from 'node:util';
import {ToolingInstrumentError} from '../gate/step-result.ts';
import {acceptedChange} from '../conformance/outcome-transition.ts';
import {acceptedLine,pendingLine} from '../records/pending.ts';
import {
  compareTypeScriptObservation,observationFromRow,parseTypeScriptRecord,pendingCases,serializeTypeScriptRecord,
  TYPESCRIPT_OBSERVATIONS_VERSION,type TypeScriptObservation,type TypeScriptRecord,
} from './typescript-record.ts';

export type CheckpointHeader = {
  fingerprint:string;
  under:string;
  harness:string;
  output_prefix:number;
  observations?:number;
  oracleIdentity?:unknown;
};

/** Resume needs the prepared source oracle even when all rows are already saved. */
export async function preparedOracleIdentity<T>(prepare:()=>Promise<unknown>,identity:()=>T):Promise<T>{
  await prepare();
  return identity();
}

export function resumeCheckpoint<Row extends {path:string}>(file:string,text:string,header:CheckpointHeader,paths:readonly string[]):Map<string,Row>{
  const [first,...rest]=text.split('\n');
  let was:Partial<CheckpointHeader>|null=null;
  try{was=JSON.parse(first!);}catch{}
  if(header.observations!==undefined&&!isDeepStrictEqual(was?.oracleIdentity,header.oracleIdentity)){
    throw Error(`${file} has a missing or different TypeScript oracle identity; resume requires the same emitter, loader, toolchain and materializer roots/options contract`);
  }
  if(was?.fingerprint!==header.fingerprint||was.under!==header.under||was.harness!==header.harness
    ||was.output_prefix!==header.output_prefix||header.observations!==undefined&&was.observations!==header.observations){
    throw Error(`${file} was written by ${was?.fingerprint??'no named compiler'} over ${was?.under} with harness ${was?.harness??'unnamed'}; this run is ${header.fingerprint} over ${header.under} with harness ${header.harness}; rows must retain this output-prefix version; TypeScript rows must also retain versioned raw observations`);
  }
  const wanted=new Set(paths),rows=new Map<string,Row>();
  for(const line of rest){
    // A partial last line from an interrupted write is re-attempted.
    let row:Row;
    try{row=JSON.parse(line);}catch{continue;}
    if(wanted.has(row.path))rows.set(row.path,row);
  }
  return rows;
}

type Pin = {sha:string;clean:boolean;applied:unknown};
export function recordingCommit(pin:Pin|null|undefined):string|null{
  return pin?.sha&&pin.clean&&!pin.applied?pin.sha:null;
}

export function recordWriterProblem(writer:string,compiler:string,pin:Pin|null|undefined):string|null{
  if(recordingCommit(pin))return null;
  const kind=pin?(pin.applied?'a pin with a patch applied':'a pin of a tree that was not clean'):'not a pin';
  return `${writer} writes a claim about a commit, and ${compiler} is ${kind}; pin a commit of main (node tooling/conformance/pin.ts <rev>) and pass NTS_BIN=<that pin>`;
}

export function pendingTypeScriptCases(text:string,under:string,sourcePaths:readonly string[]):string[]{
  const record=parseTypeScriptRecord(text);
  if(record.metadata.under!==under)throw Error(`record selection ${record.metadata.under} differs from ${under}`);
  return pendingCases(record,sourcePaths);
}

export function observeTypeScriptCases(cases:readonly {record:{path:string};gap:string|null}[],rows:ReadonlyMap<string,unknown>,unmeasuredPending:ReadonlySet<string>):Map<string,TypeScriptObservation>{
  const observed=new Map<string,TypeScriptObservation>();
  for(const {record:{path},gap} of cases){
    if(unmeasuredPending.has(path))continue;
    const row=rows.get(path) as {bucket?:string;why?:string}|undefined;
    if(row?.bucket==='oracle'||row?.bucket==='infrastructure-error'){
      throw new ToolingInstrumentError('tooling-setup',`${path}: oracle not measured: ${row.why??'no completed oracle observation'}`);
    }
    try{
      if(gap!==null)throw Error(`harness cannot judge: ${gap}`);
      observed.set(path,observationFromRow(row));
    }catch(error){throw Error(`${path}: ${error instanceof Error?error.message:String(error)}`,{cause:error});}
  }
  return observed;
}

export function fullTypeScriptRecord(record:TypeScriptRecord,sourcePaths:readonly string[]):string{
  const missing=pendingCases(record,sourcePaths);
  if(missing.length)throw Error(`a full record names every case; ${missing.length} were not measured, first ${missing[0]}`);
  return serializeTypeScriptRecord(record);
}

export function compareTypeScriptRun(checkFile:string,contents:string,observed:ReadonlyMap<string,TypeScriptObservation>,pendingPaths:readonly string[]){
  const expected=parseTypeScriptRecord(contents);
  const comparison={REGRESSED:[] as string[],CHANGED:[] as string[],FIXED:[] as string[],'REFUSES NOW':[] as string[],
    'LOUD NOW':[] as string[],'REFUSES DIFFERENTLY':[] as string[],pending:pendingPaths.map(path=>pendingLine(path,checkFile))};
  const recordUpdates=new Map<string,TypeScriptObservation>();
  for(const [path,now] of observed){
    const was=expected.cases.get(path);
    if(was===undefined){recordUpdates.set(path,now);continue;}
    const transition=compareTypeScriptObservation(was,now);
    if(transition.word==='holds'||transition.word==='reproduces')continue;
    const accepted=acceptedChange(transition);
    if(accepted)recordUpdates.set(path,now);
    comparison[transition.word as keyof typeof comparison].push(accepted
      ?acceptedLine(transition,path,checkFile,JSON.stringify(was),JSON.stringify(now))
      :`${path}: ${JSON.stringify(was)} -> ${JSON.stringify(now)}`);
  }
  return {comparison,recordUpdates};
}

export function typeScriptReport(oracleIdentity:unknown,observations:ReadonlyMap<string,TypeScriptObservation>){
  return {record_version:TYPESCRIPT_OBSERVATIONS_VERSION,oracleIdentity,observations:Object.fromEntries(observations)};
}

export function oracleCaseVerdict(why:string|undefined){
  return {outcome:'no-verdict' as const,cause:`oracle: node fails the case: ${why}`};
}

export function comparisonProblem(comparison:Readonly<Record<string,readonly string[]>>,failureKinds:readonly string[]):string|null{
  return failureKinds.some(kind=>comparison[kind]!.length>0)
    ?'the recorded outcomes changed; see above, then re-record with --record if intended':null;
}

export function comparisonLines(file:string,comparison:Readonly<Record<string,readonly string[]>>,listedWhole:ReadonlySet<string>):string[]{
  const lines=[`  against ${file}:`];
  for(const [kind,list] of Object.entries(comparison)){
    lines.push(`    ${String(list.length).padStart(6)}  ${kind}`);
    const shown=listedWhole.has(kind)?list.length:20;
    for(const line of list.slice(0,shown))lines.push(`              ${line}`);
    if(list.length>shown)lines.push(`              ... ${list.length-shown} more`);
  }
  return lines;
}

export function pendingRecordWrite(file:string,problems:readonly string[],degraded:boolean,updates:number):{refusal:string}|{write:boolean}{
  if(problems.length)return {refusal:`  not recorded: ${file} is written only from a reconciled run`};
  if(degraded)return {refusal:`  not recorded: ${file} is written only from a run on a machine that was not degraded`};
  return {write:updates>0};
}

export const pendingRecordedLine=(file:string,updates:number):string=>`  recorded ${updates} pending or improved row(s) into ${file}`;

