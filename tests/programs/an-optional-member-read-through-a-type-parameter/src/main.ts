// The checker reads `x?.n` through the constraint of `x`'s type parameter.
// What the value is belongs to the copy's own `T`. A control reads the same
// member after a test, or at the type written out.

function lengthOf<T extends { length: number } | null | undefined>(x: T): number {
  return x?.length ?? -1;
}

function lengthOfControl(x: string | null | undefined): number {
  return x?.length ?? -1;
}

export function ofAString(n: number): string {
  const text = "a".repeat(n > 3 ? 4 : 2);
  return lengthOf<string | null | undefined>(text) + " " + lengthOf<string | null | undefined>(null) + " " +
    lengthOf<string | null | undefined>(undefined);
}

export function ofAStringControl(n: number): string {
  const text = "a".repeat(n > 3 ? 4 : 2);
  return lengthOfControl(text) + " " + lengthOfControl(null) + " " + lengthOfControl(undefined);
}

function countOf<T extends { length: number } | null | undefined>(x: T): number {
  return x?.length ?? -1;
}

export function ofAnArray(n: number): string {
  return countOf<number[] | null | undefined>([n, n]) + " " + countOf<number[] | null>([n]) + " " +
    countOf<number[] | null>(null);
}

export function ofAnArrayControl(n: number): string {
  const both: number[] | null | undefined = [n, n];
  const one: number[] | null = [n];
  return both.length + " " + one.length + " " + -1;
}

interface Named {
  m: string;
  n: number;
}

function memberOf<T extends { n: number } | null | undefined>(x: T): number {
  return x?.n ?? -1;
}

function memberOfControl(x: Named | null | undefined): number {
  return x?.n ?? -1;
}

export function ofALaterField(n: number): string {
  return memberOf<Named | null | undefined>({ m: "a", n }) + " " + memberOf<Named | null | undefined>(null) + " " +
    memberOf<{ n: number } | undefined>({ n: n + 1 });
}

export function ofALaterFieldControl(n: number): string {
  return memberOfControl({ m: "a", n }) + " " + memberOfControl(null) + " " + (n + 1);
}

class Cell {
  id: number;

  constructor(id: number) {
    this.id = id;
  }
}

function idAt<T extends Cell | null>(xs: T[], i: number): number {
  const v = xs[i]!;
  return v?.id ?? -1;
}

function idAtControl<T extends Cell | null>(xs: T[], i: number): number {
  const v = xs[i]!;
  return v === null ? -1 : v.id;
}

export function afterAnAssertion(n: number): string {
  const cells: (Cell | null)[] = [new Cell(n), null];
  return idAt(cells, 0) + " " + idAt(cells, 1);
}

export function afterAnAssertionControl(n: number): string {
  const cells: (Cell | null)[] = [new Cell(n), null];
  return idAtControl(cells, 0) + " " + idAtControl(cells, 1);
}

type Result<T> = { ok?: { v: T } };

function valueOf<T>(r: Result<T>) {
  return r.ok?.v;
}

function valueOfControl<T>(r: Result<T>): T | undefined {
  if (r.ok === undefined) return undefined;
  return r.ok.v;
}

// One copy alone, and an argument written for the copy's own `T`.
export function ofAnOptionalResult(n: number): string {
  const kept: Result<number | undefined> = { ok: { v: n } };
  return String(valueOf(kept)) + " " + String(valueOf<number | undefined>({ ok: { v: n } })) + " " +
    String(valueOf<number | undefined>({}));
}

export function ofAnOptionalResultControl(n: number): string {
  const kept: Result<number | undefined> = { ok: { v: n } };
  const written: Result<number | undefined> = { ok: { v: n } };
  return String(valueOfControl(kept)) + " " + String(valueOfControl(written)) + " " + String(valueOfControl({}));
}

export function ofANullableResult(n: number): string {
  return String(valueOf<number | null>({ ok: { v: null } })) + " " + String(valueOf<string | null>({ ok: { v: "s" } })) +
    " " + String(valueOf<number>({ ok: { v: n } }));
}

export function ofANullableResultControl(n: number): string {
  const none: Result<number | null> = { ok: { v: null } };
  const text: Result<string | null> = { ok: { v: "s" } };
  const number: Result<number> = { ok: { v: n } };
  return String(valueOfControl(none)) + " " + String(valueOfControl(text)) + " " + String(valueOfControl(number));
}
