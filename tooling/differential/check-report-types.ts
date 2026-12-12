import type {OracleBudget} from "./oracle-runtime.ts";
import type { activeCommand, ActiveResult } from "../gate/active-command.ts";

export const CHECK_STATUSES = ["pending", "nothing", "agrees", "partial", "all_unavailable", "all_declined",
  "disagrees", "aborted", "not_measured", "error"] as const;
export type CheckStatus = typeof CHECK_STATUSES[number];
export const FAILURE_KINDS = ["capture", "typecheck", "source_plan", "preparation", "backend_declined",
  "emitter", "native_build", "execution", "oracle_coverage", "oracle_execution", "oracle_budget", "oracle_pressure", "internal"] as const;
export type FailureKind = typeof FAILURE_KINDS[number];
export const COUNT_NAMES = ["functions", "expected", "compared", "unavailable", "runtime_declined",
  "timeouts", "approximated", "disagreements", "aborts"] as const;
/**
 * The counts of a report. `programs`, from report version 4, is 1 for a
 * source compared as a whole program; a report that compared none omits it,
 * so its identity is the one earlier versions recorded. A stored report that
 * counts one is stored at version 4, which defines the field.
 */
export type CheckCounts = Record<typeof COUNT_NAMES[number], number> & { programs?: 1 };
export interface CheckRefusal { stage: "lowering" | "backend" | "typecheck"; code: string; message: string; }
export interface CheckFailure { kind: FailureKind; source: string | null; message: string; budget?:{recorded:boolean;value:OracleBudget}; }
export const COMPILED_RUN_NAMES = ["functions", "expected", "unavailable", "runtime_declined", "timeouts"] as const;
/**
 * What a pending source's compiled run decided alone, from report version 5:
 * no case was compared with node, so these are not comparison counts. A
 * pending whole program ran nothing and has none.
 */
export type CompiledRun = Record<typeof COMPILED_RUN_NAMES[number], number>;
export interface CheckReport {
  version: 1 | 2 | 3 | 4 | 5;
  status: CheckStatus;
  counts: CheckCounts | null;
  oracle: { expected: number; received: number; complete: boolean } | null;
  /** Version 5: a pending source's compiled run, else null. */
  compiled?: CompiledRun | null;
  refusals: CheckRefusal[];
  disagreements: { compiled: string; node: string }[];
  aborts: string[];
  incomplete?: {kind: "hung" | "runaway" | "tooling-setup"; reason: string; case_index: number | null}[];
  error: CheckFailure | null;
}
export type CheckFormat = "json-v1" | "legacy";
export type CheckCommandResult = ActiveResult & {memoryKilled?: boolean; residentLimitBytes?: number; residentRunBytes?: number};
export type CheckRunner = (...args: Parameters<typeof activeCommand>) => Promise<CheckCommandResult>;
// `timeoutOutcome`: a case past its bound is a recorded `timeout`, not a hold:
// its compile past COMPILE_CPU_BOUND_SECONDS of the check's own CPU, or a
// compiled call past its calibrated allowance. For consumers whose records or
// verdicts can hold one (the example arms, bench-agree).
export type CheckRunOptions = Partial<Parameters<CheckRunner>[2]> & {
  run?: CheckRunner; oraclePrepared?: string; timeoutOutcome?: boolean;
  compilerIdentity?:(binary:string)=>string|undefined;
};
/** Which bound a case passed: its compile's, or a compiled call's. */
export interface CaseTimeout { stage: "compile" | "run"; reason: string; }
export type CheckConsumer = "program" | "benchmark" | "refusal";
export interface CheckObservation {
  category: "invalid-hir" | "aborted" | "refused" | "wrong-answer" | "agrees" | "not-measured";
  nts: string;
  check?: CheckReport;
}
export interface DecodedCheck {
  format: CheckFormat;
  outcome: string;
  status: number | null;
  checked: number;
  expected: number;
  unavailable?: number;
  declined: number;
  timeouts: number;
  refused: number;
  refusedRoots: number;
  answers: string[];
  compiledAnswers: string[];
  refusals: CheckRefusal[];
  oracleStopped: number;
  missingPopulation: string | null;
  first: string;
  report?: CheckReport;
  timeout?: CaseTimeout;
  budget?:{recorded:boolean;value:OracleBudget};
}
export type LegacyIdentity =
  | { kind: "preparation"; message: string }
  | { kind: "emitter"; message: string }
  | { kind: "abort"; message: string }
  | { kind: "runtime_declined"; count: number }
  | { kind: "refusal"; stage: "backend" | "lowering"; diagnostic: string }
  | { kind: "population"; compared: number; expected: number; functions: number | null;
      refusals: string[]; runtime_declined: number; disagreements: number; agreement: boolean };
