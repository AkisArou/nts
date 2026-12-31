// `x && y` with `x: T` is typed `y` alone, while at run time it is `x` whenever
// `x` is falsy. Each control writes the type the call gives `T`.

function letHeld<T>(x: T): string {
  let v = x && "and";
  return "" + v;
}

function letHeldControl(x: string | null | undefined): string {
  let v = x && "and";
  return "" + v;
}

export function throughALet(n: number): string {
  const kept = n < 0 ? "s" : null;
  const lost = n < 0 ? "s" : undefined;
  return letHeld<string | null>(kept) + letHeld<string | undefined>(lost) + letHeld<string | null>("s") +
    "[" + letHeld<string | null>("") + "]";
}

export function throughALetControl(n: number): string {
  const kept = n < 0 ? "s" : null;
  const lost = n < 0 ? "s" : undefined;
  return letHeldControl(kept) + letHeldControl(lost) + letHeldControl("s") + "[" + letHeldControl("") + "]";
}

function assignedLater<T>(x: T, again: boolean): string {
  let v = "first";
  if (again) v = x && "again";
  return "" + v;
}

function assignedLaterControl(x: string | null, again: boolean): string {
  let v: string | null = "first";
  if (again) v = x && "again";
  return "" + v;
}

export function intoALaterStore(n: number): string {
  const kept = n < 0 ? "s" : null;
  return assignedLater<string | null>(kept, true) + assignedLater<string | null>(kept, false) +
    assignedLater<string | null>("s", true);
}

export function intoALaterStoreControl(n: number): string {
  const kept = n < 0 ? "s" : null;
  return assignedLaterControl(kept, true) + assignedLaterControl(kept, false) + assignedLaterControl("s", true);
}

function returned<T>(x: T) {
  return x && "and";
}

function returnedAsWritten<T>(x: T): string {
  return x && "and";
}

function returnedControl(x: string | null): string | null {
  return x && "and";
}

export function throughAReturn(n: number): string {
  const kept = n < 0 ? "s" : null;
  return "" + returned<string | null>(kept) + returned<string | null>("s") + returnedAsWritten<string | null>(kept) +
    returnedAsWritten<string | null>("s");
}

export function throughAReturnControl(n: number): string {
  const kept = n < 0 ? "s" : null;
  return "" + returnedControl(kept) + returnedControl("s") + returnedControl(kept) + returnedControl("s");
}

function written(v: string): string {
  return "" + v;
}

function writtenControl(v: string | null): string {
  return "" + v;
}

function given<T>(x: T): string {
  return written(x && "and");
}

function givenControl(x: string | null): string {
  return writtenControl(x && "and");
}

export function throughAParameter(n: number): string {
  const kept = n < 0 ? "s" : null;
  return given<string | null>(kept) + given<string | null>("s") + written("plain");
}

export function throughAParameterControl(n: number): string {
  const kept = n < 0 ? "s" : null;
  return givenControl(kept) + givenControl("s") + writtenControl("plain");
}

// One absence from each side, which one null pointer cannot tell apart.
function orUndefined<T>(x: T, y: string | undefined): string {
  let v = x && y;
  return "" + (x && y) + v;
}

function orUndefinedControl(x: string | null, y: string | undefined): string {
  let v: string | null | undefined = x && y;
  return "" + (x && y) + v;
}

export function twoAbsences(n: number): string {
  const kept = n < 0 ? "s" : null;
  const lost = n < 0 ? "s" : undefined;
  return orUndefined<string | null>(kept, "y") + orUndefined<string | null>("s", lost) +
    orUndefined<string | null>("s", "y");
}

export function twoAbsencesControl(n: number): string {
  const kept = n < 0 ? "s" : null;
  const lost = n < 0 ? "s" : undefined;
  return orUndefinedControl(kept, "y") + orUndefinedControl("s", lost) + orUndefinedControl("s", "y");
}

// Both absences from the type parameter alone.
function bothOf<T>(x: T): string {
  let v = x && "and";
  return letHeld<T>(x) + returned<T>(x) + given<T>(x) + (v === null) + (v ?? "none");
}

function bothOfControl(x: string | null | undefined): string {
  let v: string | null | undefined = x && "and";
  return letHeldControl(x) + (x && "and") + (x && "and") + (v === null) + (v ?? "none");
}

export function bothAbsences(n: number): string {
  const kept = n < 0 ? "s" : null;
  const lost = n < 0 ? "s" : undefined;
  return bothOf<string | null | undefined>(kept) + bothOf<string | null | undefined>(lost) +
    bothOf<string | null | undefined>("s");
}

export function bothAbsencesControl(n: number): string {
  const kept = n < 0 ? "s" : null;
  const lost = n < 0 ? "s" : undefined;
  return bothOfControl(kept) + bothOfControl(lost) + bothOfControl("s");
}

// A falsy value of another kind than the right side's.
function ofANumber<T>(x: T): string {
  let v = x && "and";
  const captured = () => "" + v;
  return "" + returned<T>(x) + v + captured() + typeof v + (v ? "yes" : "no");
}

function ofANumberControl(x: number | null): string {
  let v: string | number | null = x && "and";
  const captured = () => "" + v;
  return "" + (x && "and") + v + captured() + typeof v + (v ? "yes" : "no");
}

export function anotherKind(n: number): string {
  const kept = n < 0 ? 1 : null;
  return ofANumber<number | null>(kept) + ofANumber<number | null>(n - n) + ofANumber<number | null>(n + 1);
}

export function anotherKindControl(n: number): string {
  const kept = n < 0 ? 1 : null;
  return ofANumberControl(kept) + ofANumberControl(n - n) + ofANumberControl(n + 1);
}
