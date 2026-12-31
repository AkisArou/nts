// Each generic here leaves its return type to the checker, whose answer for a
// call drops the absence `T` brings. Its control writes the type.

function second<T>(xs: T[]) {
  return xs[1]!;
}

function secondControl<T>(xs: T[]): T {
  return xs[1]!;
}

export function printed(n: number): string {
  return String(second<number | null>([n, null])) + " " +
    String(second<number | undefined>([n, undefined])) + " " +
    String(second<string | null>(["a", null])) + " " +
    String(second<boolean | undefined>([true, undefined])) + " " +
    String(second<number | null>([null, n]));
}

export function printedControl(n: number): string {
  return String(secondControl<number | null>([n, null])) + " " +
    String(secondControl<number | undefined>([n, undefined])) + " " +
    String(secondControl<string | null>(["a", null])) + " " +
    String(secondControl<boolean | undefined>([true, undefined])) + " " +
    String(secondControl<number | null>([null, n]));
}

export function asked(n: number): string {
  const a = second<number | null>([n, null]);
  const b = second<number | undefined>([null!, n]);
  const c = second<string | null>(["a", null]);
  return (a === null) + " " + (a ?? "none") + " " + (b === undefined) + " " + (c ?? "none") + " " + (b + 1);
}

export function askedControl(n: number): string {
  const a = secondControl<number | null>([n, null]);
  const b = secondControl<number | undefined>([null!, n]) as number;
  const c = secondControl<string | null>(["a", null]);
  return (a === null) + " " + (a ?? "none") + " " + (b === undefined) + " " + (c ?? "none") + " " + (b + 1);
}

// The module's own binding, read by functions and by the module.
const missing = second<number | null>([1, null]);
const present = second<string | null>([null, "there"]);
const missingControl = secondControl<number | null>([1, null]);
const presentControl = secondControl<string | null>([null, "there"]);

export function ofTheModule(n: number): string {
  return (missing ?? n) + " " + (missing === null) + " " + present.length + " " + present;
}

export function ofTheModuleControl(n: number): string {
  return (missingControl ?? n) + " " + (missingControl === null) + " " + presentControl!.length + " " + presentControl;
}

function throughALocal<T>(xs: T[]) {
  const first = xs[0]!;
  return first;
}

function throughALocalControl<T>(xs: T[]): T {
  const first = xs[0]!;
  return first;
}

export function ofALocal(n: number): string {
  return String(throughALocal<number | null>([null, n])) + " " + String(throughALocal<number | undefined>([n]));
}

export function ofALocalControl(n: number): string {
  return String(throughALocalControl<number | null>([null, n])) + " " +
    String(throughALocalControl<number | undefined>([n]));
}

function either<T>(xs: T[], i: number) {
  if (i >= xs.length) return null;
  return xs[i]!;
}

function eitherControl<T>(xs: T[], i: number): T | null {
  if (i >= xs.length) return null;
  return xs[i]!;
}

export function severalReturns(n: number): string {
  return String(either<string | undefined>([undefined], 0)) + " " + String(either<string>(["a"], 1)) + " " +
    String(either<number>([n], 0)) + " " + String(either<number | undefined>([undefined], 0));
}

export function severalReturnsControl(n: number): string {
  return String(eitherControl<string | undefined>([undefined], 0)) + " " + String(eitherControl<string>(["a"], 1)) + " " +
    String(eitherControl<number>([n], 0)) + " " + String(eitherControl<number | undefined>([undefined], 0));
}

function pair<T>(xs: T[]) {
  return [xs[0]!, xs[1]!];
}

function pairControl<T>(xs: T[]): T[] {
  return [xs[0]!, xs[1]!];
}

export function anArray(n: number): string {
  const values = pair<number | null>([n, 4]);
  return values[0] + " " + values[1] + " " + values.length;
}

export function anArrayControl(n: number): string {
  const values = pairControl<number | null>([n, 4]);
  return values[0] + " " + values[1] + " " + values.length;
}

function grouped<T>(k: string, vs: T[], n: number) {
  const m: { k: string; vs: T[] }[] = [{ k, vs }];
  return { m, n };
}

function groupedControl<T>(k: string, vs: T[], n: number): { m: { k: string; vs: T[] }[]; n: number } {
  const m: { k: string; vs: T[] }[] = [{ k, vs }];
  return { m, n };
}

export function aRecord(n: number): string {
  const numbers = grouped<number>("a", [1], n);
  const strings = grouped<string>("b", ["x"], n + 1);
  return numbers.n + " " + strings.n + " " + numbers.m[0]!.vs[0] + " " +
    JSON.stringify(grouped<string | null>("c", [null], n)) + JSON.stringify(numbers);
}

export function aRecordControl(n: number): string {
  const numbers = groupedControl<number>("a", [1], n);
  const strings = groupedControl<string>("b", ["x"], n + 1);
  return numbers.n + " " + strings.n + " " + numbers.m[0]!.vs[0] + " " +
    JSON.stringify(groupedControl<string | null>("c", [null], n)) + JSON.stringify(numbers);
}

function nested<T>(v: T) {
  return { a: { b: { v, w: 1 }, c: "s" }, n: 3 };
}

function nestedControl<T>(v: T): { a: { b: { v: T; w: number }; c: string }; n: number } {
  return { a: { b: { v, w: 1 }, c: "s" }, n: 3 };
}

export function aNestedRecord(n: number): string {
  const text = nested<string | undefined>("x");
  const number = nested<number>(n);
  return text.n + text.a.c + text.a.b.v + text.a.b.w + " " + number.n + number.a.c + number.a.b.v + number.a.b.w;
}

export function aNestedRecordControl(n: number): string {
  const text = nestedControl<string | undefined>("x");
  const number = nestedControl<number>(n);
  return text.n + text.a.c + text.a.b.v + text.a.b.w + " " + number.n + number.a.c + number.a.b.v + number.a.b.w;
}

// `T | undefined` is `number | undefined` for a `T` of `number` as well, and
// the argument says which.
function first<T>(xs: T[]): T | undefined {
  return xs.length > 0 ? xs[0] : undefined;
}

function firstControl<T>(xs: T[], none: T | undefined): T | undefined {
  return xs.length > 0 ? xs[0] : none;
}

export function sharingAnAbsence(n: number): string {
  const values: (number | undefined)[] = [undefined, n];
  return String(first<number | undefined>(values)) + " " + String(first<number | undefined>([n])) + " " +
    String(first<number>([]));
}

export function sharingAnAbsenceControl(n: number): string {
  const values: (number | undefined)[] = [undefined, n];
  return String(firstControl(values, undefined)) + " " + String(firstControl([n], undefined)) + " " +
    String(firstControl<number>([], undefined));
}

function apply<T, U>(x: T, f: (x: T) => U): U {
  return f(x);
}

function same<T>(x: T) {
  return x;
}

function sameControl<T>(x: T): T {
  return x;
}

export function passedAsAValue(n: number): string {
  return apply(n, same) + " " + apply("s", same);
}

export function passedAsAValueControl(n: number): string {
  return apply(n, sameControl) + " " + apply("s", sameControl);
}

class Shelf<T> {
  private items: T[];

  constructor(items: T[]) {
    this.items = items;
  }

  at(i: number) {
    return this.items[i]!;
  }

  atControl(i: number): T {
    return this.items[i]!;
  }
}

class Ends {
  static last<T>(items: T[]) {
    return items[items.length - 1]!;
  }

  static lastControl<T>(items: T[]): T {
    return items[items.length - 1]!;
  }
}

export function ofAMethod(n: number): string {
  const shelf = new Shelf<number | null>([n, null]);
  return shelf.at(0) + " " + shelf.at(1) + " " + String(Ends.last<string | null>(["a", null]));
}

export function ofAMethodControl(n: number): string {
  const shelf = new Shelf<number | null>([n, null]);
  return shelf.atControl(0) + " " + shelf.atControl(1) + " " + String(Ends.lastControl<string | null>(["a", null]));
}

// A later write of the name is held as the first was, and either may be read
// where the two meet.
export function writtenAgain(n: number): string {
  let a = second<number | null>([n, null]);
  if (n > 2) a = n;
  return String(a) + " " + (a ?? "none") + " " + String(a && 1);
}

export function writtenAgainControl(n: number): string {
  let a = secondControl<number | null>([n, null]);
  if (n > 2) a = n;
  return String(a) + " " + (a ?? "none") + " " + String(a && 1);
}

function holding(n: number) {
  return second<string | null>(["a", n > 0 ? "b" : null]);
}

function holdingControl(n: number): string | null {
  return second<string | null>(["a", n > 0 ? "b" : null]);
}

export function passedOn(n: number): string {
  return holding(n) ? "there" : "none";
}

export function passedOnControl(n: number): string {
  return holdingControl(n) ? "there" : "none";
}
