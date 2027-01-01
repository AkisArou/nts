function second<T>(values: T[]) {
  return values[1]!;
}

function secondWritten<T>(values: T[]): T {
  return values[1]!;
}

function inferredResult(n: number) {
  let a = second<string | null>(["first", null]);
  while (n-- > 0) {
    if (a === null) a = "x";
    else a = a + "y";
  }
  return a;
}

function writtenResult(n: number): string | null {
  let a = second<string | null>(["first", null]);
  while (n-- > 0) {
    if (a === null) a = "x";
    else a = a + "y";
  }
  return a;
}

export function result(n: number): string {
  const a = inferredResult(n > 0 ? 2 : 0);
  return String(a === null) + " " + String(a);
}

export function resultControl(n: number): string {
  const a = writtenResult(n > 0 ? 2 : 0);
  return String(a === null) + " " + String(a);
}

class Box<T> {
  xs: T[];
  constructor(xs: T[]) { this.xs = xs; }
  get last() { return this.xs[this.xs.length - 1]!; }
  get writtenLast(): T { return this.xs[this.xs.length - 1]!; }
}

export function getter(n: number): string {
  const b = new Box<number | undefined>([3, n > 0 ? n : undefined]);
  return String(b.last === undefined) + " " + String(b.last);
}

export function getterControl(n: number): string {
  const b = new Box<number | undefined>([3, n > 0 ? n : undefined]);
  return String(b.writtenLast === undefined) + " " + String(b.writtenLast);
}

export function literals(n: number): string {
  const a = second<string | null>(["first", n > 0 ? "here" : null]);
  const object = { a };
  const array = [a];
  return JSON.stringify(object) + JSON.stringify(array) + JSON.stringify(a);
}

export function literalsControl(n: number): string {
  const a: string | null = secondWritten<string | null>(["first", n > 0 ? "here" : null]);
  const object: { a: string | null } = { a };
  const array: (string | null)[] = [a];
  return JSON.stringify(object) + JSON.stringify(array) + JSON.stringify(a);
}

function kept<T>(value: T): string {
  const field = { value: value && "and" };
  const element = [value && "and"];
  const pushed = ["first"];
  pushed.push(value && "and");
  return String(field.value) + " " + String(element[0]) + " " + String(pushed[1]);
}

function keptWritten(value: number | null): string {
  const field: { value: string | number | null } = { value: value && "and" };
  const element: (string | number | null)[] = [value && "and"];
  const pushed: (string | number | null)[] = ["first"];
  pushed.push(value && "and");
  return String(field.value) + " " + String(element[0]) + " " + String(pushed[1]);
}

export function keptLiterals(n: number): string {
  return kept<number | null>(n < 0 ? null : n);
}

export function keptLiteralsControl(n: number): string {
  return keptWritten(n < 0 ? null : n);
}

export function throughARecord(n: number): string {
  const record: Record<string, number> = { present: n };
  const key = n > 0 ? "present" : "missing";
  const object = { value: record[key] };
  const array = [record[key]];
  return String(object.value) + " " + String(array[0]);
}

export function throughARecordControl(n: number): string {
  const record: Record<string, number | undefined> = { present: n };
  const key = n > 0 ? "present" : "missing";
  const object: { value: number | undefined } = { value: record[key] };
  const array: (number | undefined)[] = [record[key]];
  return String(object.value) + " " + String(array[0]);
}

function inferredNumber(n: number) {
  return second<number | null>([n, n > 0 ? n : null]);
}

function writtenNumber(n: number): number | null {
  return second<number | null>([n, n > 0 ? n : null]);
}

export function numericResult(n: number): string {
  return String(inferredNumber(n));
}

export function numericResultControl(n: number): string {
  return String(writtenNumber(n));
}

class FalsyBox<T> {
  constructor(public value: T) {}
  method() { return this.value && "and"; }
}

class FalsyBoxControl {
  constructor(public value: number | null) {}
  method(): number | string | null { return this.value && "and"; }
}

export function methodResult(n: number): string {
  return String(new FalsyBox<number | null>(n < 0 ? null : n).method());
}

export function methodResultControl(n: number): string {
  return String(new FalsyBoxControl(n < 0 ? null : n).method());
}

export function bothAbsences(n: number): string {
  const value = second<string | null | undefined>(["first", n < 0 ? null : n > 0 ? "here" : undefined]);
  return JSON.stringify({ value }) + JSON.stringify([value]);
}

export function bothAbsencesControl(n: number): string {
  const value: string | null | undefined =
    secondWritten<string | null | undefined>(["first", n < 0 ? null : n > 0 ? "here" : undefined]);
  const object: { value: string | null | undefined } = { value };
  const array: (string | null | undefined)[] = [value];
  return JSON.stringify(object) + JSON.stringify(array);
}

function throughCallback<T>(value: T): string {
  const receive = (held: string) => String(held);
  return receive(value && "and");
}

export function callbackParameter(n: number): string {
  return throughCallback<number | null>(n < 0 ? null : n);
}

export function callbackParameterControl(n: number): string {
  const value: number | null = n < 0 ? null : n;
  const receive = (held: string | number | null) => String(held);
  return receive(value && "and");
}
