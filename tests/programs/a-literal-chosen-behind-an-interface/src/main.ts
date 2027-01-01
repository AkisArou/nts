// **A literal is built as the interface its whole expression is wanted at.**
//
// `n % 2 === 0 ? { show() {…} } : new T(n)` returned as a `Shown`: the literal
// was collected as an object of its own type and built as a `Shown`, whose table
// held no `show`. The call jumped through an empty row: a segfault on C and
// LLVM, an `AbstractMethodError` on the JVM.
//
// Each function passes a literal through one kind of expression to an interface
// that a class stands behind too. The control writes the same literals where the
// interface is declared.
interface Shown {
  show(): string;
}

class T {
  t: number;
  constructor(t: number) {
    this.t = t;
  }
  show(): string {
    return "t" + this.t;
  }
}

function even(n: number): boolean {
  return Math.abs(n | 0) % 2 === 0;
}

function maybe(n: number): T | undefined {
  return even(n) ? undefined : new T(3);
}

function made(n: number): Shown {
  return even(n) ? { show() { return "conditional"; } } : new T(1);
}

export function conditional(n: number): string {
  return made(n).show() + made(n + 1).show();
}

function pick(n: number): Shown {
  return even(n) ? { show() { return "first"; } } : n > 2 ? new T(2) : { show() { return "second"; } };
}

export function nested(n: number): string {
  return pick(0).show() + pick(1).show() + pick(3).show() + pick(n).show();
}

export function nullish(n: number): string {
  const one: Shown = maybe(n) ?? { show() { return "nullish"; } };
  const other: Shown = maybe(n + 1) ?? { show() { return "nullish too"; } };
  return one.show() + other.show();
}

export function or(n: number): string {
  const one: Shown = maybe(n) || { show() { return "or"; } };
  return one.show();
}

export function and(n: number): string {
  const one: Shown | false = even(n) && { show() { return "and"; } };
  return one === false ? "false" : one.show();
}

let steps = 0;

export function comma(n: number): string {
  steps = 0;
  const one: Shown = (steps++, { show() { return "comma"; } });
  return one.show() + steps + new T(n | 0).show();
}

export function element(n: number): string {
  const all: Shown[] = [{ show() { return "element"; } }, new T(4), even(n) ? { show() { return "chosen"; } } : new T(5)];
  let text = "";
  for (const one of all) text += one.show();
  return text;
}

function ask(one: Shown): string {
  return one.show();
}

export function argument(n: number): string {
  return ask({ show() { return "argument"; } }) + ask(even(n) ? { show() { return "chosen"; } } : new T(6)) + ask(new T(7));
}

class Holder {
  one: Shown;
  constructor(n: number) {
    this.one = even(n) ? { show() { return "field"; } } : new T(8);
  }
}

export function field(n: number): string {
  const holder = new Holder(n);
  const before = holder.one.show();
  holder.one = even(n) ? new T(9) : { show() { return "assigned"; } };
  return before + holder.one.show();
}

function* each(n: number): Generator<Shown, void, undefined> {
  yield { show() { return "yielded"; } };
  yield even(n) ? { show() { return "chosen"; } } : new T(10);
  yield new T(11);
}

export function yielded(n: number): string {
  let text = "";
  for (const one of each(n)) text += one.show();
  return text;
}

async function later(n: number): Promise<Shown> {
  return even(n) ? { show() { return "later"; } } : new T(12);
}

export async function awaited(n: number): Promise<string> {
  return (await later(n)).show() + (await later(n + 1)).show();
}

function keyed(n: number): Record<string, Shown> {
  return { a: even(n) ? { show() { return "keyed"; } } : new T(13), b: new T(14) };
}

export function entry(n: number): string {
  const all = keyed(n);
  return all["a"]!.show() + all["b"]!.show();
}

interface Point {
  x: number;
  y?: number;
}

/** Both arms are an `{ x }`, and the interface has a `y` they leave out. */
function at(n: number): Point {
  return even(n) ? { x: 1 } : { x: 2 };
}

export function left(n: number): string {
  const one = at(n);
  const before = one.y;
  one.y = 3;
  return `${one.x} ${before} ${one.y}`;
}

/** One arm is no object. */
function absent(n: number): Shown | undefined {
  return even(n) ? undefined : { show() { return "there" + n; } };
}

export function perhaps(n: number): string {
  return (absent(n)?.show() ?? "none") + (absent(n + 1)?.show() ?? "none");
}

interface Only {
  only(): string;
}

/** Nothing but literals: the choice between them is an `Only` as each is. */
function either(n: number): Only {
  return even(n) ? { only() { return "even"; } } : { only() { return "odd" + n; } };
}

export function between(n: number): string {
  return either(n).only() + either(n + 1).only();
}
