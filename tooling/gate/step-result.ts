// A failed instrument is evidence to wait, never evidence against a landing.
import { readFileSync } from "node:fs";
import {ToolingInstrumentError,diskFull,publishToolingFailure,publishInstrumentResult,type InstrumentResult} from '../differential/command-entry/instrument.ts';
export {ToolingInstrumentError,DiskFullError,diskFull,textOnlyDiskFull,publishToolingFailure,type InstrumentResult} from '../differential/command-entry/instrument.ts';
export type {StepDiagnostics,DiagnosticsSummary} from './run-diagnostics.ts';
type Disposition={verdict:InstrumentResult["verdict"];disposition:"retry"|"operator-hold"|"verdict"};
export const INSTRUMENT_DISPOSITIONS={
  "memory-pressure":{verdict:"INSTRUMENT",disposition:"retry"},
  // ENOSPC: infrastructure. Its owner retries it once, after its filesystem
  // admits again; a second is held by name, or, when only its output said
  // so (diskFullFromOutput), takes the verdict it failed with (landing/run.ts).
  // The full check reads a text-only one as that verdict at once
  // (full-check/measure.ts), since it measures a red again before acting.
  "disk-full":{verdict:"INSTRUMENT",disposition:"retry"},
  // The systemd user manager did not answer (user-manager.ts's
  // UserManagerError): the host's load, never the change. The landing runs
  // the step again once, after the manager answers a liveness call; a second
  // is held by name (landing/run.ts).
  "user-manager":{verdict:"INSTRUMENT",disposition:"retry"},
  "hung":{verdict:"NOT RUN",disposition:"operator-hold"},
  "runaway":{verdict:"NOT RUN",disposition:"operator-hold"},
  "tooling-setup":{verdict:"INSTRUMENT",disposition:"operator-hold"},
  "tooling-cleanup":{verdict:"INSTRUMENT",disposition:"operator-hold"},
  // The runner stopped a step at its bound (step-bound.ts): it never finished.
  "step-bound":{verdict:"INSTRUMENT",disposition:"operator-hold"},
  "selector-setup":{verdict:"INSTRUMENT",disposition:"operator-hold"},
  "case-budget":{verdict:"FAIL",disposition:"verdict"},
  "completed-regression":{verdict:"FAIL",disposition:"verdict"},
} as const satisfies Record<InstrumentResult["kind"],Disposition>;
export function instrumentPolicy(kind:unknown,completedFailures:unknown=0):Disposition|undefined {
  if(typeof completedFailures!=="number"||!Number.isSafeInteger(completedFailures)||completedFailures<0)return;
  if(typeof kind!=="string"||!Object.hasOwn(INSTRUMENT_DISPOSITIONS,kind))return;
  if(kind==="completed-regression"&&completedFailures===0)return;
  // A liveness observation cannot erase a test that already finished failing.
  // The count comes from completed results, never an exit code or log text.
  if(completedFailures>0&&(kind==="hung"||kind==="runaway"))return {verdict:"FAIL",disposition:"verdict"};
  return INSTRUMENT_DISPOSITIONS[kind as InstrumentResult["kind"]];
}
export function publishStepInstrument(kind:InstrumentResult["kind"],reason:string,env:NodeJS.ProcessEnv,completedFailures=0):void {
  const policy=instrumentPolicy(kind,completedFailures);
  if(!policy)throw new Error("invalid completed-failure evidence");
  const path=env.NTS_GATE_STEP_RESULT,step=env.NTS_GATE_STEP,attempt=env.NTS_GATE_STEP_ATTEMPT;
  if(!path||!step||!attempt)return;
  const result:InstrumentResult={version:1,verdict:policy.verdict,kind,step,attempt,reason,...(completedFailures?{completedFailures}:{})};
  publishInstrumentResult(result,env);
}
export function publishHung(reason:string,env:NodeJS.ProcessEnv=process.env,completedFailures=0):void {
  publishStepInstrument("hung",reason,env,completedFailures);
}
export function publishRunaway(reason:string,env:NodeJS.ProcessEnv=process.env,completedFailures=0):void {
  publishStepInstrument("runaway",reason,env,completedFailures);
}
export function publishSelectorFailure(error:unknown,env:NodeJS.ProcessEnv=process.env):void {
  if(error instanceof Error&&"code" in error&&error.code==="NTS_SELECTION_INFRASTRUCTURE")publishStepInstrument("selector-setup",error.message,env);
}
export class PressureError extends Error {
  constructor(reason: string) { super(reason); this.name = "PressureError"; }
}
export class CaseBudgetError extends Error {
  constructor(reason: string) { super(reason); this.name = "CaseBudgetError"; }
}
export function publishPressure(error: unknown, env: NodeJS.ProcessEnv = process.env): void {
  if (!(error instanceof PressureError || error instanceof CaseBudgetError) || env.NTS_CENSUS_POOL_WORKER === "1") return;
  publishStepInstrument(error instanceof PressureError ? "memory-pressure" : "case-budget",error.message,env);
}
export function readStepInstrument(path: string, step: string, attempt: string,read=(file:string)=>readFileSync(file,"utf8")): InstrumentResult | undefined {
  let result;
  try { result = JSON.parse(read(path)); }
  catch (error) { if (typeof error === "object" && error !== null && "code" in error && error.code === "ENOENT") return; throw error; }
  const policy=instrumentPolicy(result.kind,result.completedFailures);
  if (result.version !== 1 || !policy || policy.verdict!==result.verdict
      || result.step !== step || result.attempt !== attempt || typeof result.reason !== "string" || !result.reason) {
    throw new Error(`invalid instrument result for ${step}`);
  }
  return result;
}
/** The lines of a failed step's own output read for ENOSPC: the end, where
 * the error that stopped it is printed. */
export const DISK_FULL_TAIL_LINES=64;
/** A failure that published no instrument but whose own output says ENOSPC. */
export type OutputDiskFull={kind:"disk-full";verdict:"INSTRUMENT";reason:string;evidence:"output";failed:{verdict:"FAIL";reason:string}};
/**
 * A step that failed with no instrument of its own is disk-full only on
 * evidence: the strerror text of ENOSPC ("No space left on device", "(os
 * error 28)"; never the bare token) in the tail of its own output. It keeps the verdict it would
 * otherwise have, `failed`, because text is weaker evidence than an errno:
 * a step that prints it and fails for another reason runs again once, then
 * takes that verdict (landing/run.ts).
 */
export function diskFullFromOutput(output:string,failed:{verdict:"FAIL";reason:string}):OutputDiskFull|null{
  const tail=output.split("\n").slice(-DISK_FULL_TAIL_LINES).join("\n");
  if(!diskFull(tail))return null;
  return {kind:"disk-full",verdict:"INSTRUMENT",reason:`disk full (ENOSPC) by its own output; ${failed.reason}`,evidence:"output",failed:{...failed}};
}
export function nodeHeapOomReason(text: string): string | null {
  return /JavaScript heap out of memory|Fatal process out of memory|v8::(?:internal::)?(?:V8::)?FatalProcessOutOfMemory|FATAL ERROR: (?:Reached heap limit|Ineffective mark-compacts)/i.test(text)
    ? "Node/V8 heap out of memory diagnostic" : null;
}

type StepInstrument=Pick<InstrumentResult,'kind'|'reason'|'completedFailures'>|{kind:"invalid-instrument";reason:string};
type StepCompletion={verdict:"PASS"|"SKIPPED"|"FAIL"|"NOT RUN"|"INSTRUMENT";reason:string;
  instrument?:StepInstrument|OutputDiskFull|{kind:"tooling-setup";verdict:"INSTRUMENT"}};

// Prefixed lines explain an outcome in the log without supplying verdict evidence.
export const DIAGNOSTIC_ONLY_PREFIX = "[nts-diagnostic] ";
export function stepVerdictText(text:string):string {
  return text.includes(DIAGNOSTIC_ONLY_PREFIX)
    ? text.split("\n").filter(line=>!line.startsWith(DIAGNOSTIC_ONLY_PREFIX)).join("\n")
    : text;
}

/**
 * The first rustc or Clippy diagnostic in a step's output that gives its
 * place, as `path:line:column: level: message`; undefined when none does.
 * A failed step's reason names it, so a refusal says where without its log.
 */
export function firstLocatedDiagnostic(text:string):string|undefined {
  let header:string|undefined;
  for(const line of text.split("\n")){
    const head=/^(error|warning)(?:\[[\w-]+\])?: (.+)$/.exec(line);
    if(head){header=`${head[1]}: ${head[2]}`;continue;}
    const place=/^\s*--> (\S+:\d+:\d+)\s*$/.exec(line);
    if(place&&header)return `${place[1]}: ${header}`;
  }
  return undefined;
}

const FIRST_AT="first at ";
/** The place a failed step's reason names (`completedStep`), for a refusal's one line; undefined when it names none. */
export const failurePlace=(reason:string|undefined):string|undefined=>reason?.split("; ").find(part=>part.startsWith(FIRST_AT))?.slice(FIRST_AT.length);

/** Classify an ordinary step exit and its own instrument after scope checks. */
export function completedStep(code:number|null,signal:NodeJS.Signals|null,text:string,instrument?:StepInstrument):StepCompletion{
  const status=signal?`killed by ${signal}`:`exit ${code}`;
  if(instrument){
    const disposition=instrumentPolicy(instrument.kind,'completedFailures' in instrument?instrument.completedFailures:undefined);
    return {verdict:disposition?.verdict??"INSTRUMENT",reason:instrument.reason,instrument};
  }
  if(signal||code!==null&&code>=128)return {verdict:"INSTRUMENT",reason:`${status}; top-level termination is not a completed verdict`,
    instrument:{kind:"tooling-setup",verdict:"INSTRUMENT"}};
  if(code===0)return {verdict:"PASS",reason:""};
  const evidence=stepVerdictText(text);
  if(code===77)return {verdict:"SKIPPED",reason:evidence.split("\n").map(line=>line.trim()).filter(Boolean).at(-1)||"exited 77 without a reason"};
  const heap=nodeHeapOomReason(evidence);
  const located=firstLocatedDiagnostic(evidence);
  const failed={verdict:"FAIL" as const,reason:[heap,status,located&&FIRST_AT+located].filter(Boolean).join("; ")};
  // ENOSPC is infrastructure only on evidence: its own output's tail.
  const full=diskFullFromOutput(evidence,failed);
  return full?{verdict:"INSTRUMENT",reason:full.reason,instrument:full}:failed;
}

export function failedParentCapture(error:unknown):StepCompletion{
  const kind=error instanceof CaseBudgetError?"case-budget":error instanceof ToolingInstrumentError?error.kind:"tooling-setup";
  const reason=String(error);
  return {verdict:instrumentPolicy(kind)!.verdict,reason,instrument:{kind,reason}};
}

// Monitors do not consume the exception: the command still fails. Intermediate
// pool workers cannot publish, since their parent may recover by replaying.
process.on("uncaughtExceptionMonitor", error => {
  if(error instanceof ToolingInstrumentError)publishToolingFailure(error);
  else {publishSelectorFailure(error);publishPressure(error);}
});
