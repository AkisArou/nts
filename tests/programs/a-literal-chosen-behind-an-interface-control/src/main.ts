// The control of `tests/programs/a-literal-chosen-behind-an-interface`: the
// literal is written once, in `own`, where the interface is declared, and the same
// expressions choose between its result and a class instance.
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

function own(): Shown {
  return {
    show() {
      return "own";
    },
  };
}

function even(n: number): boolean {
  return Math.abs(n | 0) % 2 === 0;
}

function maybe(n: number): T | undefined {
  return even(n) ? undefined : new T(3);
}

function made(n: number): Shown {
  return even(n) ? own() : new T(1);
}

export function conditional(n: number): string {
  return made(n).show() + made(n + 1).show();
}

function pick(n: number): Shown {
  return even(n) ? own() : n > 2 ? new T(2) : own();
}

export function nested(n: number): string {
  return pick(0).show() + pick(1).show() + pick(3).show() + pick(n).show();
}

export function nullish(n: number): string {
  const one: Shown = maybe(n) ?? own();
  const other: Shown = maybe(n + 1) ?? own();
  return one.show() + other.show();
}

export function or(n: number): string {
  const one: Shown = maybe(n) || own();
  return one.show();
}

export function and(n: number): string {
  const one: Shown | false = even(n) && own();
  return one === false ? "false" : one.show();
}

let steps = 0;

export function comma(n: number): string {
  steps = 0;
  const one: Shown = (steps++, own());
  return one.show() + steps + new T(n | 0).show();
}

export function element(n: number): string {
  const all: Shown[] = [own(), new T(4), even(n) ? own() : new T(5)];
  let text = "";
  for (const one of all) text += one.show();
  return text;
}

function ask(one: Shown): string {
  return one.show();
}

export function argument(n: number): string {
  return ask(own()) + ask(even(n) ? own() : new T(6)) + ask(new T(7));
}

class Holder {
  one: Shown;
  constructor(n: number) {
    this.one = even(n) ? own() : new T(8);
  }
}

export function field(n: number): string {
  const holder = new Holder(n);
  const before = holder.one.show();
  holder.one = even(n) ? new T(9) : own();
  return before + holder.one.show();
}

function* each(n: number): Generator<Shown, void, undefined> {
  yield own();
  yield even(n) ? own() : new T(10);
  yield new T(11);
}

export function yielded(n: number): string {
  let text = "";
  for (const one of each(n)) text += one.show();
  return text;
}

async function later(n: number): Promise<Shown> {
  return even(n) ? own() : new T(12);
}

export async function awaited(n: number): Promise<string> {
  return (await later(n)).show() + (await later(n + 1)).show();
}

function keyed(n: number): Record<string, Shown> {
  return { a: even(n) ? own() : new T(13), b: new T(14) };
}

export function entry(n: number): string {
  const all = keyed(n);
  return all["a"]!.show() + all["b"]!.show();
}

interface Point {
  x: number;
  y?: number;
}

function point(x: number): Point {
  return { x };
}

/** Both arms are an `{ x }`, and the interface has a `y` they leave out. */
function at(n: number): Point {
  return even(n) ? point(1) : point(2);
}

export function left(n: number): string {
  const one = at(n);
  const before = one.y;
  one.y = 3;
  return `${one.x} ${before} ${one.y}`;
}

interface There {
  there(): string;
}

function there(n: number): There {
  return { there() { return "there" + n; } };
}

/** One arm is no object. */
function absent(n: number): There | undefined {
  return even(n) ? undefined : there(n);
}

export function perhaps(n: number): string {
  return (absent(n)?.there() ?? "none") + (absent(n + 1)?.there() ?? "none");
}

interface Only {
  only(): string;
}

function only(text: string): Only {
  return { only() { return text; } };
}

function either(n: number): Only {
  return even(n) ? only("even") : only("odd" + n);
}

export function between(n: number): string {
  return either(n).only() + either(n + 1).only();
}
