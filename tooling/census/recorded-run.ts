import {isDeepStrictEqual} from 'node:util';
import {ToolingInstrumentError} from '../gate/step-result.ts';
import type {CompletedFailure,RunEvidence,RunHold} from '../conformance/terminal-verdict.ts';
import {parseTest262Record} from './test262-record.ts';
import {acceptedChange} from '../conformance/outcome-transition.ts';
import {acceptedLine,improvedLine,pendingLine} from '../records/pending.ts';
import {
  compareTypeScriptObservation,observationFromRow,parseTypeScriptRecord,pendingCases,serializeTypeScriptRecord,
  TYPESCRIPT_OBSERVATIONS_VERSION,type TypeScriptObservation,type TypeScriptRecord,
} from './typescript-record.ts';

export const CENSUS_VERDICT_POLICY = 2;
export const CENSUS_HELD_STATUS = "  held by the command supervisor";
/** A run an instrument stopped short: like a hold, it ends the comparison
 * section, so a regression it did compare keeps its culprit identity. */
export const CENSUS_INCOMPLETE_STATUS = "  not reconciled: the run is incomplete; see its INSTRUMENT lines";
const OUTCOMES_CHANGED = "the recorded outcomes changed; see above, then re-record with --record if intended";

export type CensusHold = Omit<RunHold,"path">;
export type CensusTimeout = {path:string;reason:string;detail:string};
export type CensusEvidence = RunEvidence & {timeouts?:CensusTimeout[]};

export type CheckpointHeader = {
  fingerprint:string;
  under:string;
  harness:string;
  output_prefix:number;
  verdict_policy:number;
  observations?:number;
  oracleIdentity?:unknown;
};

/** Resume needs the prepared source oracle even when all rows are already saved. */
export async function preparedOracleIdentity<T>(prepare:()=>Promise<unknown>,identity:()=>T):Promise<T>{
  await prepare();
  return identity();
}

export function resumeCheckpoint<Row extends {path:string;hold?:CensusHold;bucket?:string;timeoutDiagnostic?:string}>(
  file:string,text:string,header:CheckpointHeader,paths:readonly string[],
){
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
  const previousPolicy=was.verdict_policy, migrating=previousPolicy!==header.verdict_policy;
  if(migrating&&previousPolicy!==undefined&&previousPolicy!==1){
    throw Error(`${file} has census verdict policy ${previousPolicy}; this run requires ${header.verdict_policy}`);
  }
  const wanted=new Set(paths),rows=new Map<string,Row>(),obsoleteTimeouts=new Set<string>();
  for(const line of rest){
    // A partial last line from an interrupted write is re-attempted.
    let row:Row;
    try{row=JSON.parse(line);}catch{continue;}
    if(!wanted.has(row.path))continue;
    obsoleteTimeouts.delete(row.path);
    if(migrating&&row.bucket==="timeout"&&!row.timeoutDiagnostic){
      obsoleteTimeouts.add(row.path);
      rows.delete(row.path);
    }else if(row.hold)rows.delete(row.path);
    else rows.set(row.path,row);
  }
  return {rows,obsoleteTimeouts,previousPolicy};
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

export class TypeScriptUnmeasuredCase extends Error {
  readonly path: string;
  readonly detail: string;
  constructor(path:string,detail:string) {
    super(`${path}: ${detail}`);
    this.path=path;
    this.detail=detail;
  }
}

export function observeTypeScriptCases(cases:readonly {record:{path:string};gap:string|null}[],
  rows:ReadonlyMap<string,unknown>,unmeasuredPending:ReadonlySet<string>,
  onUnmeasured:(error:TypeScriptUnmeasuredCase|ToolingInstrumentError)=>void=error=>{throw error;},
):Map<string,TypeScriptObservation>{
  const observed=new Map<string,TypeScriptObservation>();
  for(const {record:{path},gap} of cases){
    if(unmeasuredPending.has(path))continue;
    const row=rows.get(path) as {bucket?:string;why?:string}|undefined;
    if(row?.bucket==='oracle'||row?.bucket==='infrastructure-error'){
      onUnmeasured(new ToolingInstrumentError('tooling-setup',`${path}: oracle not measured: ${row.why??'no completed oracle observation'}`));
      continue;
    }
    try{
      if(gap!==null)throw Error(`harness cannot judge: ${gap}`);
      observed.set(path,observationFromRow(row));
    }catch(error){onUnmeasured(new TypeScriptUnmeasuredCase(path,error instanceof Error?error.message:String(error)));}
  }
  return observed;
}

export function fullTypeScriptRecord(record:TypeScriptRecord,sourcePaths:readonly string[]):string{
  const missing=pendingCases(record,sourcePaths);
  if(missing.length)throw Error(`a full record names every case; ${missing.length} were not measured, first ${missing[0]}`);
  return serializeTypeScriptRecord(record);
}

type Test262ComparedCase={record:{path:string};outcome?:string;detail?:string;cause?:string;unstable?:string[]};

export function compareTest262Run(checkFile:string,contents:string,cases:readonly Test262ComparedCase[],
  unmeasuredPaths:ReadonlySet<string>,reportMissing:boolean){
  const before = new Map(parseTest262Record(contents).rows.map(({ path, outcome, detail }) => [path, { outcome, detail }]));
  const recordUpdates = new Map<string,{outcome:"pass"|"fail";detail:string}>();
  const now = new Map(cases.map((c) => [c.record.path, c]));
  const comparison: Record<string,string[]> = { REGRESSED: [], CHANGED: [], MISSING: [], FIXED: [], "NEW PASS": [], "NEW FAIL": [], "ACCEPTED, DIFFERENTLY": [], UNSTABLE: [] };
  const said = (c: Test262ComparedCase) => `${c.outcome}${c.outcome === "fail" ? `: ${c.detail}` : ""}`;
  // **An accepted negative's verdict is "accepted"; how it went on is not.** A
  // program that must not parse and compiled is wrong whatever it did next --
  // ran, threw, or was refused by a later stage -- and that next step moves with
  // every unrelated compiler change. Reading it as CHANGED failed a TDZ change
  // over five yield-identifier and bad-reference negatives that were accepted
  // before and after (2026-10-03). The record keeps the detail, and a change of
  // it is listed, but only a change of *verdict* fails the check.
  const acceptedAsNegative = (detail: string|undefined) => /^accepted:/.test(detail ?? "");
  for (const [path, was] of before) {
    if (unmeasuredPaths.has(path)) continue;
    const c = now.get(path);
    if (!c) {
      // A sample does not see the whole record; only a full run may call a
      // recorded case missing.
      if (reportMissing) comparison.MISSING!.push(`${path}: recorded, not in the selection`);
      continue;
    }
    if (c.unstable) { comparison.UNSTABLE!.push(`${path}: ${c.unstable.join(" / ")}`); continue; }
    if (was.outcome === "pass" && c.outcome !== "pass") {
      comparison.REGRESSED!.push(`${path}: pass -> ${c.outcome} (${c.cause ?? ""})`);
    }
    if (was.outcome === "fail" && c.outcome === "pass") {
      comparison.FIXED!.push(improvedLine(path, checkFile, "fail", "pass"));
      recordUpdates.set(path, { outcome: "pass", detail: "" });
    }
    if (was.outcome === "fail" && c.outcome === "fail" && c.detail !== was.detail) {
      const kind = acceptedAsNegative(was.detail) && acceptedAsNegative(c.detail) ? "ACCEPTED, DIFFERENTLY" : "CHANGED";
      comparison[kind]!.push(`${path}: ${was.detail} -> ${c.detail}`);
    }
    if (was.outcome === "fail" && c.outcome !== "fail" && c.outcome !== "pass") {
      comparison.REGRESSED!.push(`${path}: fail -> ${c.outcome} (${c.cause ?? ""})`);
    }
  }
  for (const c of cases) {
    if (c.outcome !== "pass" && c.outcome !== "fail") continue;
    if (before.has(c.record.path) || unmeasuredPaths.has(c.record.path)) continue;
    if (c.unstable) { comparison.UNSTABLE!.push(`${c.record.path}: ${c.unstable.join(" / ")}`); continue; }
    comparison[c.outcome === "pass" ? "NEW PASS" : "NEW FAIL"]!.push(`${pendingLine(c.record.path, checkFile)}: ${said(c)}`);
    recordUpdates.set(c.record.path, { outcome: c.outcome, detail: c.outcome === "fail" ? c.detail??"" : "" });
  }
  return {comparison,recordUpdates};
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
  return failureKinds.some(kind=>comparison[kind]!.length>0)?OUTCOMES_CHANGED:null;
}

/**
 * The census's reconciliation lines, read from the evidence its exit status is
 * reconciled from. `reconciled` is a positive claim: every selected case was
 * measured, nothing was held, no instrument failed, and no recorded case
 * changed. A completed audit or self-check failure leaves the comparison
 * reconciled and still fails the run. Anything less says why it is not.
 */
export function censusReconciliation({failures,holds,instruments}:RunEvidence,measuredAll:boolean):string[]{
  const lines=[
    ...(holds.length?[CENSUS_HELD_STATUS]:[]),
    ...(failures.some(failure=>failure.kind==="record-comparison")?[`  NOT RECONCILED: ${OUTCOMES_CHANGED}`]:[]),
    ...failures.filter(failure=>failure.kind==="census-reconciliation").map(failure=>`  NOT RECONCILED: ${failure.reason}`),
  ];
  if(lines.length)return lines;
  return [instruments.length||!measuredAll?CENSUS_INCOMPLETE_STATUS:"  reconciled"];
}
export function comparisonFailures(file:string,comparison:Readonly<Record<string,readonly string[]>>,failureKinds:readonly string[]):CompletedFailure[]{
  return failureKinds.flatMap(kind=>comparison[kind]!.map(reason=>({kind:"record-comparison",subject:file,reason:`${kind} ${reason}`})));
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

export function pendingRecordWrite(file:string,problems:readonly string[],degraded:boolean,updates:number,held=false):{refusal:string}|{write:boolean}{
  if(problems.length||held)return {refusal:`  not recorded: ${file} is written only from a reconciled run`};
  if(degraded)return {refusal:`  not recorded: ${file} is written only from a run on a machine that was not degraded`};
  return {write:updates>0};
}

export const pendingRecordedLine=(file:string,updates:number):string=>`  recorded ${updates} pending or improved row(s) into ${file}`;

