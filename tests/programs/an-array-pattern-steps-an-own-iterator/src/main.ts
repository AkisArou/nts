// **An array pattern steps an object through its own `[Symbol.iterator]`.**
//
// `const [a] = new Counted()` read the object by position, so the program's own
// `next()` never ran; over a value of unknown type it stopped by name. Each
// export writes the order of effects into a trace: the iterator made (`i`), a
// step (`n1`), a default (`d`), the close (`r`).
//
//   typed        the source's type says what it is, in each form of pattern
//   erased       the same patterns over `any`
//   arrays       the control: the same functions handed an array
//   assigned     places that exist, evaluated before the step that fills them
//   heads        a pattern a `for…of` writes, declared and assigned
//   thrown       a throw from the iterator, a step, a default and the close
//   closes       a `return` that is absent, `undefined` or throws
//   inherited    a class whose base declares the iterator, and one that overrides
//   faces        the source's type is an interface, and its values are classes
//   exhausted    an element that is not there, at a type that says `number`
type Step = { value: number; done: boolean };

let trace = "";
function say(text: string): void {
  trace += `${text} `;
}
function done(n: number): string {
  const said = trace;
  trace = "";
  return `${said}${n}`;
}

class Counted implements IterableIterator<number> {
  at = 0;
  limit: number;
  // The step with this number throws; 0 is making the iterator, -1 the close.
  throws: number;
  constructor(limit: number, throws: number) {
    this.limit = limit;
    this.throws = throws;
  }
  next(): IteratorResult<number> {
    this.at++;
    say(`n${this.at}`);
    if (this.at === this.throws) throw new Error("next");
    return { value: this.at * 10, done: this.at > this.limit };
  }
  return(): IteratorResult<number> {
    say("r");
    if (this.throws === -1) throw new Error("return");
    return { value: 0, done: true };
  }
  [Symbol.iterator](): IterableIterator<number> {
    say("i");
    if (this.throws === 0) throw new Error("iterator");
    return this;
  }
}

function fallback(): number {
  say("d");
  return -1;
}
function boom(): number {
  throw new Error("default");
}

export function typed(n: number): string {
  for (const limit of [0, 1, 2, 5]) {
    const make = (): Counted => new Counted(limit, 9);
    const [a = fallback()] = make();
    say(`one ${a};`);
    const [, b = fallback()] = make();
    say(`hole ${b};`);
    const [c = fallback(), ...others] = make();
    say(`rest ${c} ${others.length};`);
    const [...every] = make();
    say(`all ${every.length};`);
    const [, ,] = make();
    say("holes;");
    const [] = make();
    say("none;");
  }
  return done(n);
}

function one([a]: any): void {
  say(`one ${String(a)};`);
}
function two([a, b = fallback()]: any): void {
  say(`two ${String(a)} ${String(b)};`);
}
function rest([a, ...others]: any): void {
  say(`rest ${String(a)} ${others.length};`);
}
function all([...every]: any): void {
  say(`all ${every.length};`);
}
function holes([, ,]: any): void {
  say("holes;");
}
function none([]: any): void {
  say("none;");
}
function each(make: () => any): void {
  one(make());
  two(make());
  rest(make());
  all(make());
  holes(make());
  none(make());
}

export function erased(n: number): string {
  each(() => new Counted(0, 9));
  each(() => new Counted(1, 9));
  each(() => new Counted(5, 9));
  return done(n);
}

export function arrays(n: number): string {
  each(() => []);
  each(() => [n]);
  each(() => [n, 2, 3]);
  return done(n);
}

export function assigned(n: number): string {
  let a = 0;
  let others: number[] = [];
  const box = { x: 0 };
  const target = (): { x: number } => {
    say("t");
    return box;
  };
  [a, target().x] = new Counted(4, 9);
  say(`${a} ${box.x};`);
  [a, ...others] = new Counted(4, 9);
  say(`${a} ${others.length};`);
  [target().x, , a] = new Counted(4, 9) as any;
  say(`${box.x} ${a};`);
  return done(n);
}

export function heads(n: number): string {
  for (const [a, b] of [new Counted(4, 9), new Counted(1, 9)]) say(`${a} ${b};`);
  let a = 0;
  let others: number[] = [];
  for ([a] of [new Counted(4, 9)]) say(`${a};`);
  for ([a, ...others] of new Set([new Counted(4, 9)])) say(`${a} ${others.length};`);
  for (const [key, [c]] of new Map([["k", new Counted(4, 9)]])) say(`${key} ${c};`);
  return done(n);
}

function caught(run: () => void): void {
  try {
    run();
    say("went on;");
  } catch (error) {
    say(`caught ${(error as Error).message};`);
  }
}

export function thrown(n: number): string {
  for (const throws of [0, 1, 2, -1]) {
    caught(() => {
      const [a, b] = new Counted(5, throws);
      say(`${a} ${b}`);
    });
    caught(() => two(new Counted(5, throws)));
    // The default's throw is the one that goes on, whatever the close does.
    caught(() => {
      const [a, b = boom()] = new Counted(1, throws);
      say(`${a} ${b}`);
    });
  }
  caught(() => {
    const [[a] = [boom()]] = { [Symbol.iterator]: () => new Holes() } as any;
    say(String(a));
  });
  return done(n);
}

class Holes {
  next(): { value: undefined; done: boolean } {
    say("n");
    return { value: undefined, done: false };
  }
  return(): Step {
    say("r");
    throw new Error("return");
  }
}

class NoReturn {
  at = 0;
  next(): Step {
    this.at++;
    return { value: this.at, done: false };
  }
  [Symbol.iterator](): NoReturn {
    return this;
  }
}
class MaybeReturn {
  at = 0;
  return: (() => Step) | undefined = undefined;
  next(): Step {
    this.at++;
    return { value: this.at, done: false };
  }
  [Symbol.iterator](): MaybeReturn {
    return this;
  }
}

export function closes(n: number): string {
  const [a] = new NoReturn();
  say(`absent ${a};`);
  one(new NoReturn());
  const quiet = new MaybeReturn();
  const [b] = quiet;
  say(`undefined ${b};`);
  one(quiet);
  const loud = new MaybeReturn();
  loud.return = () => {
    say("r");
    return { value: n, done: true };
  };
  const [c] = loud;
  say(`held ${c};`);
  one(loud);
  loud.return = () => {
    throw new Error("return");
  };
  caught(() => {
    const [d] = loud;
    say(`${d}`);
  });
  caught(() => one(loud));
  return done(n);
}

class Quiet extends Counted {}
class Louder extends Counted {
  override next(): IteratorResult<number> {
    say("louder");
    return super.next();
  }
}

export function inherited(n: number): string {
  const [a] = new Quiet(3, 9);
  const [b] = new Louder(3, 9);
  say(`${a} ${b};`);
  one(new Quiet(3, 9));
  one(new Louder(3, 9));
  const base: Counted = new Louder(3, 9);
  const [c, d] = base;
  say(`${c} ${d};`);
  return done(n);
}

class Steps implements Iterator<number> {
  at = 0;
  limit: number;
  constructor(limit: number) {
    this.limit = limit;
  }
  next(): IteratorResult<number> {
    this.at++;
    say(`s${this.at}`);
    return { value: this.at, done: this.at > this.limit };
  }
}
class Boxed implements Iterable<number> {
  limit: number;
  constructor(limit: number) {
    this.limit = limit;
  }
  [Symbol.iterator](): Iterator<number> {
    return new Steps(this.limit);
  }
}
class Labelled extends Boxed {
  label = "l";
}
class Alone implements Iterable<number> {
  [Symbol.iterator](): Iterator<number> {
    return new Steps(3);
  }
}

export function faces(n: number): string {
  const all: Iterable<number>[] = [new Boxed(2), new Labelled(3), new Alone()];
  for (const one of all) {
    const [first, second] = one;
    say(`${first} ${second}`);
  }
  const kept = new Map<string, Iterable<number>>();
  kept.set("a", new Labelled(3));
  for (const one of kept.values()) {
    const [first, ...others] = one;
    say(`${first} ${others.length}`);
  }
  return done(n);
}

export function exhausted(n: number): string {
  const [a, b] = new Counted(1, 9);
  say(`${a} ${b}`);
  say("joined " + b);
  say(b === undefined ? "missing" : "there");
  return done(n);
}
