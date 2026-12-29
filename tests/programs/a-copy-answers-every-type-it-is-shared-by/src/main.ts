// One copy of a generic function answers every type held the same way:
// `number | undefined` and `boolean | null` are both a value with its tag beside
// it. What the body asks of `T` has to hold for each of them, and was asked of
// the type of whichever call came first: after `!x` a boolean was read as a
// number. Each question is asked with either type first.
//
// A body that builds an array of `NonNullable<T>`, or a record holding a `T`, or
// reads an instance of a class at `T`, cannot be one body for the two, and each
// gets its own.
//
// The control is the same line with the type written out.

type N = number | undefined;
type B = boolean | null;

function tested<T>(x: T): string {
  if (!x) {
    return "none";
  }
  return String(x) + typeof x + String(String(x).length > 1);
}

function testedToo<T>(x: T): string {
  if (!x) {
    return "none";
  }
  return String(x) + typeof x + String(String(x).length > 1);
}

function compared<T>(x: T): string {
  if (x === null || x === undefined) {
    return "absent " + x;
  }
  const held: unknown = x;
  return `${held === 1} ${held === true} ${typeof held} <${x}>`;
}

function comparedToo<T>(x: T): string {
  if (x === null || x === undefined) {
    return "absent " + x;
  }
  const held: unknown = x;
  return `${held === 1} ${held === true} ${typeof held} <${x}>`;
}

function present<T>(x: T, otherwise: NonNullable<T>): NonNullable<T> {
  return x ?? otherwise;
}

function presentToo<T>(x: T, otherwise: NonNullable<T>): NonNullable<T> {
  return x ?? otherwise;
}

/** Calls one copy from another that is shared as well. */
function within<T>(x: T): string {
  return tested(x) + tested<T | null>(x) + compared<T | undefined>(x);
}

function testedOrUndefined<T>(x: T): string {
  if (!x) {
    return "none";
  }
  return String(x) + typeof x;
}

function testedOrNull<T>(x: T): string {
  if (!x) {
    return "none";
  }
  return String(x) + typeof x;
}

/** `T | undefined` is `T` for the number, and a type written nowhere for the other. */
function widened<T>(x: T): string {
  return testedOrUndefined<T | undefined>(x);
}

/** And `T | null` is `T` for the boolean, and a type written nowhere for the other. */
function widenedToo<T>(x: T): string {
  return testedOrNull<T | null>(x);
}

function compact<T>(xs: T[]): NonNullable<T>[] {
  const out: NonNullable<T>[] = [];
  for (const x of xs) {
    if (x !== null && x !== undefined) {
      out.push(x);
    }
  }
  return out;
}

function compactToo<T>(xs: T[]): NonNullable<T>[] {
  const out: NonNullable<T>[] = [];
  for (const x of xs) {
    if (x !== null && x !== undefined) {
      out.push(x);
    }
  }
  return out;
}

/** Shared by nothing it writes itself, but by what it calls. */
function counted<T>(xs: T[]): number {
  return compact(xs).length;
}

class Cell<T> {
  readonly held: T;
  constructor(held: T) {
    this.held = held;
  }
  text(): string {
    const held = this.held;
    if (!held) {
      return "none";
    }
    return String(held) + typeof held;
  }
  or(otherwise: NonNullable<T>): NonNullable<T> {
    return this.held ?? otherwise;
  }
}

function shown<T>(cell: Cell<T>, otherwise: NonNullable<T>): string {
  return cell.text() + String(cell.or(otherwise));
}

function shownToo<T>(cell: Cell<T>, otherwise: NonNullable<T>): string {
  return cell.text() + String(cell.or(otherwise));
}

/** Written as JSON by the types of the record's fields. */
function recorded<T>(x: T): string {
  return JSON.stringify({ value: x }) + JSON.stringify([x]);
}

function recordedToo<T>(x: T): string {
  return JSON.stringify({ value: x }) + JSON.stringify([x]);
}

function referenceText<T>(x: T): string {
  return JSON.stringify(x);
}

function reverseReferenceText<T>(x: T): string {
  return JSON.stringify(x);
}

export function referenceAbsence(n: number): string {
  const a: "a" | null = n > 2 ? "a" : null;
  const b: "b" | null = n > 2 ? "b" : null;
  return referenceText<"a" | null>(a) + referenceText<"b" | null>(b)
    + reverseReferenceText<"b" | null>(b) + reverseReferenceText<"a" | null>(a);
}

export function controlReferenceAbsence(n: number): string {
  const a: "a" | null = n > 2 ? "a" : null;
  const b: "b" | null = n > 2 ? "b" : null;
  return JSON.stringify(a) + JSON.stringify(b) + JSON.stringify(b) + JSON.stringify(a);
}

function numberOf(n: number): N {
  return n > 2 ? n : undefined;
}

function booleanOf(n: number): B {
  return n > 2 ? n % 2 === 1 : null;
}

export function narrows(n: number): string {
  const number = numberOf(n);
  const boolean = booleanOf(n);
  return [tested<N>(number), tested<B>(boolean), testedToo<B>(boolean), testedToo<N>(number)].join("|");
}

export function compares(n: number): string {
  const number = numberOf(n);
  const boolean = booleanOf(n);
  return [compared<N>(number), compared<B>(boolean), comparedToo<B>(boolean), comparedToo<N>(number)].join("|");
}

export function answers(n: number): string {
  const number = numberOf(n);
  const boolean = booleanOf(n);
  const first = `${present<N>(number, 5) + 1} ${!present<B>(boolean, true)}`;
  return first + ` ${!presentToo<B>(boolean, true)} ${presentToo<N>(number, 5) + 1}`;
}

export function nested(n: number): string {
  return within<N>(numberOf(n)) + "|" + within<B>(booleanOf(n));
}

export function widens(n: number): string {
  const either: number | string = n > 2 ? n : "s" + n;
  const first = widened<N>(numberOf(n)) + "|" + widened<number | string>(either);
  return first + "|" + widenedToo<B>(booleanOf(n)) + "|" + widenedToo<number | string>(either);
}

export function arrays(n: number): string {
  const numbers: N[] = [undefined, n];
  const booleans: B[] = [null, n > 2, true];
  const first = `${compact<N>(numbers)[0]! + 1} ${!compact<B>(booleans)[0]}`;
  const second = `${!compactToo<B>(booleans)[0]} ${compactToo<N>(numbers)[0]! + 1}`;
  return `${first} ${second} ${counted<N>(numbers)} ${counted<B>(booleans)}`;
}

export function instances(n: number): string {
  const number = new Cell<N>(numberOf(n));
  const boolean = new Cell<B>(booleanOf(n));
  return [shown(number, 7), shown(boolean, true), shownToo(boolean, true), shownToo(number, 7)].join("|");
}

export function records(n: number): string {
  const number = numberOf(n);
  const boolean = booleanOf(n);
  return [recorded<N>(number), recorded<B>(boolean), recordedToo<B>(boolean), recordedToo<N>(number)].join("|");
}

function numericRecord<T>(x: T): string {
  return JSON.stringify({ numeric: x });
}

function reverseNumericRecord<T>(x: T): string {
  return JSON.stringify({ numeric: x });
}

export function recordsWithSharedAbsences(n: number): string {
  const optional: (number | undefined)[] = [undefined, n];
  const nullable: (number | null)[] = [null, n];
  const index = n > 2 ? 1 : 0;
  return [
    numericRecord(optional[index]),
    numericRecord(nullable[index]),
    reverseNumericRecord(nullable[index]),
    reverseNumericRecord(optional[index]),
  ].join("|");
}

export function controlSharedAbsences(n: number): string {
  const optional: (number | undefined)[] = [undefined, n];
  const nullable: (number | null)[] = [null, n];
  const index = n > 2 ? 1 : 0;
  const one = JSON.stringify({ numeric: optional[index] });
  const other = JSON.stringify({ numeric: nullable[index] });
  return [one, other, other, one].join("|");
}

/** Control: the same questions with each type written out. */
export function controlNarrows(n: number): string {
  const number = numberOf(n);
  const boolean = booleanOf(n);
  const one = number ? String(number) + typeof number + String(String(number).length > 1) : "none";
  const other = boolean ? String(boolean) + typeof boolean + String(String(boolean).length > 1) : "none";
  return [one, other, other, one].join("|");
}

/** Control: one copy each, for types that share none. */
export function controlApart(n: number): string {
  return tested("s" + n) + tested(n) + compact([n, n]).length;
}
