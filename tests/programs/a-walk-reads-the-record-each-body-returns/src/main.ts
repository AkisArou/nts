// **A walk reads what `next()` answers where the body laid it out.**
//
// An `Iterator<number>` answers an `IteratorResult<number>`, which lists `done`
// first. A body that writes `{ value, done }` lists it second, and one that
// returns two such literals answers one of two records, since their `value`s
// differ. A walk read either at the interface's own layout: a loop saw the
// element as `done` and ended after 0, or never ended.
//
//   one        the control: one literal, `value` first
//   annotated  the control: the same two literals as an `IteratorResult`
//   broken     two literals, a loop left early
//   plain      the same loop run to its end
//   taken      an array pattern, longer than the source too
//   rest       an array pattern with a rest
//   closed     a `return` beside them, and two literals of its own
//   finished   the last record carries a number, a string, or a field more
//   strings    elements that are strings and objects
//   nameless   no annotation at all, and a last record with no `value`
//   named      the record has a name, an interface's of the program
//   collected  `Array.from`, `new Set` and `yield*`
//   awaited    `for await` over it
//
// Each source answers an `Iterator` of a type of its own, by the last argument:
// a program compiles one literal's `next` for each such type.
let trace = "";
function say(text: string): void {
  trace += `${text} `;
}
function done(n: number): string {
  const said = trace;
  trace = "";
  return `${said}${n}`;
}
function count(n: number): number {
  return Math.abs(Math.trunc(n)) % 5;
}

class One implements Iterable<number> {
  limit: number;
  constructor(limit: number) {
    this.limit = limit;
  }
  [Symbol.iterator](): Iterator<number, any, "one" | undefined> {
    let at = 0;
    const limit = this.limit;
    return {
      next() {
        at++;
        return { value: at, done: at > limit };
      },
    };
  }
}

class Annotated implements Iterable<number> {
  limit: number;
  constructor(limit: number) {
    this.limit = limit;
  }
  [Symbol.iterator](): Iterator<number, any, "annotated" | undefined> {
    let at = 0;
    const limit = this.limit;
    return {
      next(): IteratorResult<number> {
        if (at < limit) return { value: at++, done: false };
        return { value: undefined, done: true };
      },
    };
  }
}

class Two implements Iterable<number> {
  limit: number;
  constructor(limit: number) {
    this.limit = limit;
  }
  [Symbol.iterator](): Iterator<number, any, "two" | undefined> {
    let at = 0;
    const limit = this.limit;
    return {
      next() {
        if (at < limit) return { value: at++, done: false };
        return { value: undefined, done: true };
      },
    };
  }
}

export function one(n: number): string {
  let steps = 0;
  for (const value of new One(count(n))) {
    say(`${value}`);
    if (++steps > 6) break;
  }
  const [a, b] = new One(5);
  return done(a + b + n);
}

export function annotated(n: number): string {
  let steps = 0;
  for (const value of new Annotated(count(n))) {
    say(`${value}`);
    if (++steps > 6) break;
  }
  const [a, b] = new Annotated(5);
  return done(a + b + n);
}

export function broken(n: number): string {
  let steps = 0;
  for (const value of new Two(count(n) + 1)) {
    say(`${value + 1}`);
    if (++steps > 2) break;
  }
  return done(n);
}

export function plain(n: number): string {
  let sum = 0;
  for (const value of new Two(count(n))) sum += value + 1;
  return done(sum + n);
}

export function taken(n: number): string {
  const [a, b] = new Two(count(n) + 2);
  const [c, d, e] = new Two(1);
  let x = 0;
  let y = 0;
  [x, , y] = new Two(4);
  say(`${c} ${d} ${e} ${x} ${y}`);
  return done(a + b * 10 + n);
}

export function rest(n: number): string {
  const [first, ...others] = new Two(count(n) + 1);
  const [...all] = new Two(3);
  say(others.join());
  say(all.join());
  return done(first + n);
}

class Closed implements Iterable<number> {
  limit: number;
  constructor(limit: number) {
    this.limit = limit;
  }
  [Symbol.iterator](): Iterator<number, any, "closed" | undefined> {
    let at = 0;
    const limit = this.limit;
    return {
      next() {
        if (at < limit) return { value: at++, done: false };
        return { value: undefined, done: true };
      },
      return() {
        say("closed");
        if (at > 1) return { value: undefined, done: true };
        return { value: at, done: true };
      },
    };
  }
}

export function closed(n: number): string {
  for (const value of new Closed(count(n))) {
    say(`${value}`);
    if (value === 1) break;
  }
  const [a, b, c] = new Closed(2);
  const [d] = new Closed(2);
  say(`${a} ${b} ${c} ${d}`);
  return done(n);
}

class Zero implements Iterable<number> {
  [Symbol.iterator](): Iterator<number, any, "zero" | undefined> {
    let at = 0;
    return {
      next() {
        if (at < 3) return { value: at++, done: false };
        return { value: 0, done: true };
      },
    };
  }
}

class Word implements Iterable<number> {
  [Symbol.iterator](): Iterator<number, any, "word" | undefined> {
    let at = 0;
    return {
      next() {
        if (at < 3) return { done: false, value: at++ };
        return { value: "end", done: true };
      },
    };
  }
}

class More implements Iterable<number> {
  [Symbol.iterator](): Iterator<number, any, "more" | undefined> {
    let at = 0;
    const end = { why: "end", value: 0, done: true };
    return {
      next() {
        at++;
        if (at > 3) return end;
        return { value: at, done: false };
      },
    };
  }
}

export function finished(n: number): string {
  let steps = 0;
  for (const value of new Zero()) {
    say(`${value + 1}`);
    if (++steps > 9) break;
  }
  for (const value of new Word()) {
    say(`${value + 1}`);
    if (++steps > 9) break;
  }
  for (const value of new More()) {
    say(`${value + 1}`);
    if (++steps > 9) break;
  }
  const [a, b] = new Word();
  const [c, ...d] = new More();
  say(`${a} ${b} ${c} ${d.join()}`);
  return done(n);
}

class Words implements Iterable<string> {
  [Symbol.iterator](): Iterator<string> {
    let at = 0;
    return {
      next() {
        if (at < 3) return { value: `w${at++}`, done: false };
        return { value: undefined, done: true };
      },
    };
  }
}

type Point = { x: number; name: string };

class Points implements Iterable<Point> {
  [Symbol.iterator](): Iterator<Point> {
    let at = 0;
    return {
      next() {
        if (at < 3) return { value: { x: at, name: `p${at++}` }, done: false };
        return { value: undefined, done: true };
      },
    };
  }
}

export function strings(n: number): string {
  let steps = 0;
  for (const word of new Words()) {
    say(word.toUpperCase());
    if (++steps > 9) break;
  }
  for (const { x, name } of new Points()) {
    say(`${x}${name}`);
    if (++steps > 9) break;
  }
  const [a, b] = new Words();
  const [first, second] = new Points();
  say(`${a} ${b} ${first.name} ${second.x}`);
  return done(n);
}

class Nameless {
  limit: number;
  constructor(limit: number) {
    this.limit = limit;
  }
  [Symbol.iterator]() {
    let at = 0;
    const limit = this.limit;
    return {
      next() {
        if (at < limit) return { value: at++, done: false };
        return { done: true };
      },
    };
  }
}

export function nameless(n: number): string {
  for (const value of new Nameless(count(n))) say(`${value}`);
  const [a, b, c] = new Nameless(2);
  const [d, ...e] = new Nameless(3);
  say(`${a} ${b} ${c} ${d} ${e.join()}`);
  return done(n);
}

interface Answered {
  value: number;
  done: boolean;
}

class ByInterface implements Iterable<number> {
  [Symbol.iterator](): Iterator<number, any, "byinterface" | undefined> {
    let at = 0;
    return {
      next(): Answered {
        at++;
        return { value: at, done: at > 3 };
      },
    };
  }
}

export function named(n: number): string {
  let steps = 0;
  for (const value of new ByInterface()) {
    say(`${value}`);
    if (++steps > 9) break;
  }
  const [a, b] = new ByInterface();
  return done(a + b + n);
}

function* through(limit: number): Generator<number, void, undefined> {
  yield* new Two(limit);
  yield 9;
}

export function collected(n: number): string {
  const limit = count(n);
  say(Array.from(new Two(limit)).join());
  say(Array.from(new Two(limit), (value) => value * 2).join());
  const set = new Set(new Two(3));
  say(`${set.size} ${set.has(2)}`);
  for (const value of through(limit)) say(`${value}`);
  return done(n);
}

export async function awaited(n: number): Promise<string> {
  let text = "";
  for await (const value of new Two(count(n))) text += `${value + 1} `;
  return `${text}${n}`;
}
