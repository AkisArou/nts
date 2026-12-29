// A value of a type parameter's type, asked whether it is `null` or
// `undefined`. The body reads `T`, which admits neither by itself, so in the
// copy for `string | null` every one of these was answered as for `string`.
//
// The control is the same line with the type written out.

interface Point {
  readonly n: number;
}

function strict<T>(x: T): string {
  return `${x === null} ${x === undefined} ${x !== null} ${x !== undefined}`;
}

function loose<T>(x: T): string {
  return `${x == null} ${x != null}`;
}

function kind<T>(x: T): string {
  return typeof x;
}

function text<T>(x: T): string {
  return String(x);
}

function template<T>(x: T): string {
  return `<${x}>`;
}

function chosen<T>(x: T, other: T): string {
  return String(x ?? other);
}

function truthy<T>(x: T): string {
  return (x ? "truthy" : "falsy") + !x;
}

function json<T>(x: T): string {
  return JSON.stringify({ x }) + JSON.stringify([x]);
}

function besides<T>(x: T | undefined): string {
  return `${x === null} ${x === undefined} ${String(x)}`;
}

function member<T extends Point | null>(x: T): string {
  return String(x?.n);
}

function narrowed<T>(x: T): string {
  if (x === null) {
    return "null";
  }
  if (x === undefined) {
    return "undefined";
  }
  return typeof x + String(x);
}

/** Held as `unknown`, whose tag is what is asked afterwards. */
function widened<T>(x: T): string {
  const held: unknown = x;
  const list: unknown[] = [x];
  return `${held === null} ${held === undefined} ${list[0] === null} ${typeof list[0]}`;
}

/** `NonNullable<T>` in a signature is the copy's type without its absences. */
function kept<T>(xs: T[]): NonNullable<T>[] {
  const out: NonNullable<T>[] = [];
  for (const x of xs) {
    if (x !== null && x !== undefined) {
      out.push(x);
    }
  }
  return out;
}

/** A parameter beside both absences, answered without them. */
function required<T>(value: T | null | undefined): T {
  if (value === null || value === undefined) {
    throw new TypeError("missing");
  }
  return value;
}

/** A closure made in the copy, and a copy made in the copy. */
function within<T>(x: T): string {
  const ask = (): boolean => x === null;
  return `${ask()} ${strict(x)}`;
}

class Cell<T> {
  readonly held: T;
  constructor(held: T) {
    this.held = held;
  }
  empty(): string {
    return `${this.held === null} ${this.held === undefined} ${typeof this.held} ${String(this.held)}`;
  }
}

function all<T>(x: T, other: T): string {
  return [strict(x), loose(x), kind(x), text(x), template(x), chosen(x, other), truthy(x), json(x), besides(x), narrowed(x), widened(x), within(x), new Cell(x).empty()].join("|");
}

export function nullable(n: number): string {
  const held: string | null = n > 2 ? "s" + n : null;
  return all<string | null>(held, "d");
}

export function optional(n: number): string {
  const held: string | undefined = n > 2 ? "s" + n : undefined;
  return all<string | undefined>(held, "d");
}

export function numbers(n: number): string {
  const held: number | undefined = n > 2 ? n : undefined;
  return all<number | undefined>(held, 7);
}

export function objects(n: number): string {
  const held: Point | null = n > 2 ? { n } : null;
  const list: number[] | undefined = n > 2 ? [n] : undefined;
  return [
    member<Point | null>(held),
    strict<Point | null>(held),
    kind<Point | null>(held),
    json<Point | null>(held),
    strict<number[] | undefined>(list),
    kind<number[] | undefined>(list),
    json<number[] | undefined>(list),
  ].join("|");
}

export function without(n: number): string {
  const strings: (string | null)[] = [null, "s" + n];
  const some: (number | undefined)[] = [undefined, n];
  return `${kept(strings).join()} ${kept(some)[0]! + 1} ${kept([n]).length}`;
}

export function needed(n: number): string {
  const text: (string | null | undefined)[] = ["s" + n, null, undefined];
  const some: (number | null | undefined)[] = [n, null, undefined];
  const at = n % 3;
  try {
    return required(text[at]) + (required(some[at]) + 1);
  } catch (error) {
    return error instanceof TypeError ? error.message : "other";
  }
}

export function present(n: number): string {
  return all("s" + n, "d") + strict(n) + kind(n > 1);
}

/** Control: the routes with the type written out. */
export function controlNullable(n: number): string {
  const x: string | null = n > 2 ? "s" + n : null;
  const other: string | null = "d";
  return [
    `${x === null} ${x === undefined} ${x !== null} ${x !== undefined}`,
    `${x == null} ${x != null}`,
    typeof x,
    String(x),
    `<${x}>`,
    String(x ?? other),
    (x ? "truthy" : "falsy") + !x,
    JSON.stringify({ x }) + JSON.stringify([x]),
    `${x === null} ${x === undefined} ${String(x)}`,
  ].join("|");
}

/** Control: the same for `undefined`. */
export function controlOptional(n: number): string {
  const x: string | undefined = n > 2 ? "s" + n : undefined;
  const other: string | undefined = "d";
  return [
    `${x === null} ${x === undefined} ${x !== null} ${x !== undefined}`,
    `${x == null} ${x != null}`,
    typeof x,
    String(x),
    `<${x}>`,
    String(x ?? other),
    (x ? "truthy" : "falsy") + !x,
    JSON.stringify({ x }) + JSON.stringify([x]),
    `${x === null} ${x === undefined} ${String(x)}`,
  ].join("|");
}

/** Control: `?.` with the type written out. */
export function controlMember(n: number): string {
  const x: Point | null = n > 2 ? { n } : null;
  return String(x?.n);
}
