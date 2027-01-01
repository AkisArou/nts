// **An optional method is there when the literal writes it.**
//
// `one.show?.()` and `one.show !== undefined` ask the object's class whether it
// has `show`. A literal at `Shown` is a `Shown`, which declares `show` optional,
// so the answer was no: node prints `own` and nts printed `undefined`. The
// control calls the same objects with `show!()`.
interface Shown {
  show?(): string;
}

class N {
  n = 4;
  show(): string {
    return "n" + this.n;
  }
}

class Q {
  q = 1;
  other(): number {
    return this.q;
  }
}

export function called(n: number): string {
  const all: Shown[] = [{ show() { return "own"; } }, new N()];
  let text = "" + (n | 0);
  for (const one of all) text += one.show?.();
  return text;
}

export function compared(n: number): string {
  const all: Shown[] = [{ show() { return "own"; } }, new N()];
  let text = "" + (n | 0);
  for (const one of all) text += one.show !== undefined ? one.show() : "none";
  return text;
}

export function keyed(n: number): string {
  const all: Shown[] = [{ show() { return "own"; } }, new N()];
  let text = "" + (n | 0);
  for (const one of all) text += "show" in one;
  return text;
}

interface Named {
  name?(): string;
}

class M {
  name(): string {
    return "m";
  }
}

/** One literal writes the method, another leaves it out, a class has it. */
export function mixed(n: number): string {
  const all: Named[] = [{ name() { return "own" + n; } }, {}, new M()];
  let text = "";
  for (const one of all) text += one.name?.() ?? "none";
  for (const one of all) text += one.name !== undefined;
  return text;
}

interface Alone {
  only?(): string;
}

/** Nothing but literals: each holds its method, or `undefined`, as a value. */
export function alone(n: number): string {
  const all: Alone[] = [{ only() { return "only" + n; } }, {}];
  let text = "";
  for (const one of all) text += one.only?.() ?? "none";
  return text;
}

export function classes(n: number): number {
  return new Q().other() + (n | 0);
}

interface Counted {
  x?: number;
  label?(): string;
}

class Labelled {
  x = 3;
  label(): string {
    return "class" + this.x;
  }
}

function ask(one: Counted): string {
  return (one.label?.() ?? "none") + (one.x ?? "-");
}

/** Handed to a function, which the compiler copies for the class. */
export function handed(n: number): string {
  return ask({ x: n, label() { return "own"; } }) + ask({ x: 2 }) + ask({}) + ask(new Labelled());
}
