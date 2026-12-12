import {normalizeGeneratedNumbers, stableRuntimeAbortOutput, stableSourceLocations} from "../conformance/observation-text.ts";
import {failureIdentityFrame, type FailureRow} from "../gate/failure-identity.ts";
import type {DecodedCheck} from "./check-report-types.ts";
import type {AllowedFailure} from "../gate/verdict-policy.ts";

type FailedCheck = {fixture: string; record: DecodedCheck};

function diagnostic(text: string): string {
  return normalizeGeneratedNumbers(stableSourceLocations(text));
}

export function incompleteComparison(record: DecodedCheck): boolean {
  const timeouts = record.report?.counts?.timeouts ?? record.report?.compiled?.timeouts;
  if (timeouts && record.timeout?.stage !== "run") return true;
  return (record.report?.incomplete ?? []).some(stop =>
    record.timeout?.stage !== "run" || stop.kind !== "runaway" || stop.case_index === null);
}

function failureRows({fixture, record}: FailedCheck, backend: string): FailureRow[] | undefined {
  const report = record.report;
  const row = (kind: string, ...details: string[]): FailureRow =>
    [kind, fixture, backend, ...details];
  if (record.timeout?.stage === "compile") return [row("timeout", "compile")];
  if (!report || incompleteComparison(record)) return;
  if (record.timeout?.stage === "run") return report.incomplete?.map(stop => row("timeout", "run", String(stop.case_index)));
  // A pending source has an identity only for what its compiled run found
  // alone: an abort (below). A decline before its record is a ceiling breach,
  // which has no per-fixture identity.
  if (report.status === "not_measured" || (report.status === "pending" && !report.aborts.length)) return;
  if (report.error) {
    const {kind, message, budget} = report.error;
    if (budget) {
      const value = budget.value;
      return [row(kind, value.phase, value.outcome, String(value.bound), value.signal ?? "no signal")];
    }
    return report.refusals.length
      ? report.refusals.map(refusal => row(kind, JSON.stringify([refusal.stage, refusal.code, diagnostic(refusal.message)])))
      : [row(kind, JSON.stringify(diagnostic(message)))];
  }
  const findings = [
    ...report.disagreements.map(({compiled, node}) => row("disagrees", JSON.stringify([compiled, node]))),
    ...report.aborts.map(abort => row("aborted", JSON.stringify(stableRuntimeAbortOutput(abort)))),
  ];
  if (findings.length) return findings;
  if (report.refusals.length) return report.refusals.map(refusal =>
    row(record.outcome, JSON.stringify([refusal.stage, refusal.code, diagnostic(refusal.message)])));
  return [row(record.outcome)];
}

/** A single unsupported or unfinished finding makes the full set unavailable. */
export function comparisonFailureRows(backend: string, failed: readonly FailedCheck[]): FailureRow[] | undefined {
  const rows: FailureRow[] = [];
  for (const check of failed) {
    const findings = failureRows(check, backend);
    if (!findings?.length) return;
    rows.push(...findings);
  }
  return rows;
}

/**
 * Whether a completed check of a program fixture fails only as a scoped
 * allowance lists: it has failure identities, and each is one of `failures`
 * (kind and details, without the fixture and backend every row carries). A
 * timeout, invalid HIR, a wrong answer or another refusal is outside it. Every
 * consumer of `PROGRAM_DISAGREEMENTS` asks this, so one allowance means the
 * same thing in the examples step and in `gate.sh <fixture>`.
 */
export function withinScopedFailures(backend: string, name: string, record: DecodedCheck, failures: readonly AllowedFailure[]): boolean {
  const found = comparisonFailureRows(backend, [{fixture: `tests/programs/${name}`, record}]);
  const allowed = new Set(failures.map(failure => JSON.stringify(failure)));
  return !!found?.length && found.every(([kind, , , ...details]) => allowed.has(JSON.stringify([kind, ...details])));
}

export function comparisonFailureFrame(step: string, backend: string, failed: readonly FailedCheck[]): string | undefined {
  const rows = comparisonFailureRows(backend, failed);
  return rows?.length ? failureIdentityFrame(step, rows) : undefined;
}
