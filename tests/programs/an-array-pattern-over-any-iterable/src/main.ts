// **An array pattern steps whatever iterable arrives.**
//
// `function f([a, b]: any)` and `const [a, b] = gen()` were refused: a pattern
// read its source by position, and only an array has positions. Each export
// writes the order of effects into a trace -- a step, an element's default, the
// store, the close -- so a step taken early or a close that did not run shows.
//
//   arrays       the control: `any` holding an array, read by position
//   typedArray   the control: the same patterns over a `number[]`
//   strings, tables, views, tuples   built-in iterables of unknown type
//   generators   stepped once an element, and closed when the pattern ends
//                first; one that ends first is not closed again
//   named        a generator whose type says so
//   defaults     a default runs after its own step and before the next
//   thrown       a throw between two steps closes, and goes on
//   assigned     a target is evaluated before the step that fills it
//   notIterable  a number, an object, `null` and `undefined` throw
//   nested       a pattern in a pattern steps its own source
//   absent       an element that is not there, at a type that says `number`
//   indexed      `{ 0: a, length }` over an array
let trace = "";

function say(text: string): string {
  trace += `${text} `;
  return text;
}

function done(n: number): string {
  const said = trace;
  trace = "";
  return `${said}${n}`;
}

function show(value: any): string {
  if (value === undefined) return "U";
  if (value === null) return "N";
  if (Array.isArray(value)) {
    let text = "[";
    for (let i = 0; i < value.length; i++) text += (i > 0 ? "," : "") + show(value[i]);
    return `${text}]`;
  }
  return String(value);
}

function* counted(n: number): Generator<number, void, unknown> {
  try {
    say("s1");
    yield n;
    say("s2");
    yield n + 1;
    say("s3");
  } finally {
    say("closed");
  }
}

function two([a, b]: any): void {
  say(`${show(a)}/${show(b)}`);
}
function rest([a, ...others]: any): void {
  say(`${show(a)}/${show(others)}`);
}
function all([...every]: any): void {
  say(show(every));
}
function third([, , c]: any): void {
  say(show(c));
}

function each(make: () => any): void {
  two(make());
  rest(make());
  all(make());
  third(make());
}

export function arrays(n: number): string {
  each(() => [n, 2, 3]);
  each(() => [n]);
  each(() => []);
  each(() => ["a", undefined, null]);
  return done(n);
}

export function typedArray(n: number): string {
  const xs: number[] = [n, 2, 3];
  const [a, b] = xs;
  const [first, ...others] = xs;
  say(`${a}/${b} ${first}/${others.length}`);
  return done(n);
}

export function strings(n: number): string {
  each(() => "h\u{1F600}y");
  each(() => "");
  return done(n);
}

export function tables(n: number): string {
  each(() => new Set([n, 2, 3]));
  each(() => new Set(["p"]));
  each(() => new Map([["k", n]]));
  return done(n);
}

export function views(n: number): string {
  each(() => new Float64Array([1.5, 2.5, n]));
  each(() => new Uint8Array([7]));
  return done(n);
}

export function tuples(n: number): string {
  const pair: [number, string] = [n, "x"];
  const triple: [string, undefined, boolean] = ["t", undefined, true];
  each(() => pair);
  each(() => triple);
  return done(n);
}

export function generators(n: number): string {
  each(() => counted(n));
  return done(n);
}

export function named(n: number): string {
  const [a] = counted(n);
  say(String(a));
  const [b, c] = counted(n);
  say(`${b}/${c}`);
  const [d, , e = 9] = counted(n);
  say(`${d}/${e}`);
  return done(n);
}

function defaulted([a = say("da"), b = say("db"), c = say("dc")]: any): void {
  say(`${show(a)}/${show(b)}/${show(c)}`);
}

export function defaults(n: number): string {
  defaulted([undefined, n]);
  defaulted("z");
  defaulted(counted(n));
  return done(n);
}

function boom(at: number): string {
  say("boom");
  throw new RangeError(`at ${at}`);
}

function throwing([a, b, c = boom(3)]: any): void {
  say(`${show(a)}/${show(b)}/${show(c)}`);
}

function* endless(): Generator<undefined, void, unknown> {
  try {
    while (true) yield;
  } finally {
    say("ended");
  }
}

function caught(run: () => void): void {
  try {
    run();
    say("ok");
  } catch (error) {
    say(error instanceof TypeError ? "TypeError" : error instanceof RangeError ? "RangeError" : "other");
  }
}

export function thrown(n: number): string {
  caught(() => throwing([n, 2]));
  caught(() => throwing(endless()));
  caught(() => throwing([n, 2, 3]));
  return done(n);
}

class Slot {
  value: any = undefined;
}

function where(slot: Slot, name: string): Slot {
  say(name);
  return slot;
}

export function assigned(n: number): string {
  const x = new Slot();
  const y = new Slot();
  const from: any = counted(n);
  [where(x, "x").value, where(y, "y").value = say("dy")] = from;
  say(`${show(x.value)}/${show(y.value)}`);
  let p = 0;
  [p] = counted(n);
  say(String(p));
  return done(n);
}

export function notIterable(n: number): string {
  caught(() => two(n));
  caught(() => two({ a: n }));
  caught(() => two(null));
  caught(() => all(undefined));
  return done(n);
}

function inner([[a, b] = [7, 8], c = 9]: any): void {
  say(`${show(a)}/${show(b)}/${show(c)}`);
}

export function nested(n: number): string {
  inner([[n, 2], 3]);
  const none: any[] = [];
  inner(none);
  inner([counted(n)]);
  inner(["ab", null]);
  caught(() => inner([n]));
  return done(n);
}

export function absent(n: number): string {
  const [a, b, c] = counted(n);
  say(`${a} ${b} ${c === undefined} ${typeof c}`);
  if (c) say("there");
  return done(n);
}

export function indexed(n: number): string {
  const xs: number[] = [n, 2];
  const { 0: a, 1: b, 2: c, 3: d = 11, length } = xs;
  say(`${a} ${b} ${c === undefined} ${d} ${length}`);
  const [...{ 0: e, length: size }] = xs;
  say(`${e} ${size}`);
  return done(n);
}
