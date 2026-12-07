// A command can collect a completed failure alongside an incomplete observation.
// Only the owner of the run publishes its terminal disposition.
import {UserManagerError} from "../differential/command-entry/host-state.ts";
import {publishUserManagerFault} from "../differential/command-entry/host-state-receipt.ts";
import {CommandNotMeasuredError} from "../gate/active-process.ts";
import {CaseBudgetError,PressureError,ToolingInstrumentError,diskFull,publishStepInstrument,type InstrumentResult} from "../gate/step-result.ts";

export type CompletedFailure = {
  kind: "record-comparison" | "evidence-override-audit" | "exclusion-audit" | "self-check"
    | "census-reconciliation" | "typescript-unmeasured" | "outcome-comparison" | "outcome-inventory"
    | "outcome-integrity" | "case-budget";
  subject: string;
  reason: string;
};
export type RunHold = {kind: "hung" | "runaway"; path: string; reason: string};
type InfrastructureKind = Exclude<InstrumentResult["kind"], "hung" | "runaway" | "case-budget" | "completed-regression">;
export type InfrastructureReceipt = {kind: InfrastructureKind; reason: string};
export type RunEvidence = {failures: CompletedFailure[]; holds: RunHold[]; instruments: InfrastructureReceipt[]};

export function runEvidence(): RunEvidence {
  return {failures: [], holds: [], instruments: []};
}

export class SelfCheckFailure extends Error {
  readonly failure: CompletedFailure;
  constructor(subject: string, reason: string) {
    super(`${subject}: ${reason}`);
    this.failure = {kind: "self-check", subject, reason};
  }
}

export function recordRunError(evidence: RunEvidence, subject: string, error: unknown): void {
  if (error instanceof SelfCheckFailure) evidence.failures.push({...error.failure,subject:`${subject}: ${error.failure.subject}`});
  else if (error instanceof CaseBudgetError) evidence.failures.push({kind: "case-budget", subject, reason: error.message});
  else if (error instanceof CommandNotMeasuredError) evidence.holds.push({kind: error.kind, path: subject, reason: error.message});
  else evidence.instruments.push({
    kind: error instanceof ToolingInstrumentError ? error.kind : error instanceof PressureError ? "memory-pressure" : diskFull(error) ? "disk-full" : "tooling-setup",
    reason: `${subject}: ${error instanceof Error ? error.message : String(error)}`,
  });
}

function completedFailureLine({kind,subject,reason}: CompletedFailure): string | undefined {
  switch (kind) {
    // These already have their own comparison section with outcome details.
    case "record-comparison":
    case "outcome-comparison":
      return undefined;
    case "evidence-override-audit":
    case "exclusion-audit":
    case "self-check":
    case "census-reconciliation":
    case "typescript-unmeasured":
    case "outcome-inventory":
    case "outcome-integrity":
    case "case-budget":
      return `  COMPLETED FAILURE: ${kind} ${JSON.stringify(subject)}: ${reason.replaceAll("\n","\n    ")}`;
    default: {
      const unhandled: never = kind;
      throw new Error(`unhandled completed failure: ${unhandled}`);
    }
  }
}

export function reconcileRun({failures, holds, instruments}: RunEvidence) {
  const completedFailures = failures.length;
  const lines = [
    ...(completedFailures ? [`  Completed failures: ${completedFailures}`] : []),
    ...failures.map(completedFailureLine).filter(Boolean),
    ...holds.map(hold => `  INSTRUMENT HOLD: ${hold.path}: ${hold.reason}`),
    ...instruments.map(receipt => `  INSTRUMENT FAILURE: ${receipt.reason}`),
  ];
  const reason = lines.join("\n");
  if (completedFailures) return {kind: "completed-regression", verdict: "FAIL", status: 1, completedFailures, reason} as const;
  if (holds[0]) return {kind: holds[0].kind, verdict: "NOT RUN", status: 124, completedFailures, reason} as const;
  if (instruments[0]) return {kind: instruments[0].kind, verdict: "INSTRUMENT", status: 2, completedFailures, reason} as const;
  return {kind: undefined, verdict: "PASS", status: 0, completedFailures, reason} as const;
}

export function publishRun(evidence: RunEvidence, env: NodeJS.ProcessEnv = process.env, cause?:unknown) {
  const terminal = reconcileRun(evidence);
  if(terminal.kind==="user-manager"&&cause instanceof UserManagerError)publishUserManagerFault(cause);
  if (terminal.kind) publishStepInstrument(terminal.kind, terminal.reason, env, terminal.completedFailures);
  return terminal;
}
