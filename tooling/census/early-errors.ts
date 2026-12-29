// nts's own early errors in a test262 case's diagnostics, and what they decide.
//
// An early error here is a code the compiler reports for a program the
// specification rejects before it runs, where TypeScript reports nothing for
// JavaScript. NTS0006 is a declared-name rule
// (compiler/frontend-tsrs/src/declared_names.rs), always a SyntaxError.
//
// Its meaning decides the verdict, not a measurement: valid JavaScript never
// raises one, so a positive case that draws it fails loudly, and a negative
// passes only when it expects that very error at parse or early phase.

export type Diagnostic = { code: string; message: string };
export type Negative = { phase: string; error_type: string };
export type EarlyVerdict =
  | { outcome: "pass"; evidence: string[] }
  | { outcome: "fail"; cause: string; detail: string };

/** Each code, and the error the specification raises for it. */
export const EARLY_ERROR_CODES: ReadonlyMap<string, string> = new Map([["NTS0006", "SyntaxError"]]);

export function earlyErrors(row: { diagnostics?: readonly Diagnostic[] }): Diagnostic[] {
  return (row.diagnostics ?? []).filter((d) => EARLY_ERROR_CODES.has(d.code));
}

/** A positive case's verdict when it draws an early error: always a fail. */
export function judgeEarlyPositive(row: { diagnostics?: readonly Diagnostic[] }): EarlyVerdict | undefined {
  const [first] = earlyErrors(row);
  return first && { outcome: "fail", cause: `an early error valid JavaScript does not raise: ${first.code}`, detail: first.message };
}

/** A negative case's verdict when it draws an early error. */
export function judgeEarlyNegative(row: { diagnostics?: readonly Diagnostic[] }, negative: Negative): EarlyVerdict | undefined {
  const early = earlyErrors(row);
  const [first] = early;
  if (!first) return undefined;
  const raised = EARLY_ERROR_CODES.get(first.code);
  return (negative.phase === "parse" || negative.phase === "early") && negative.error_type === raised
    ? { outcome: "pass", evidence: [...new Set(early.map((d) => d.code))] }
    : { outcome: "fail", cause: `negative:${negative.phase} expects ${negative.error_type}, and ${first.code} is an early ${raised}`, detail: first.message };
}
