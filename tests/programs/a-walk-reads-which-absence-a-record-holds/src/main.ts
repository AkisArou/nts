// **Records laid out alike are told apart by what their `value` holds.**
//
// `{ value: undefined, done: false }` and `{ value: null, done: false }` are two
// types and one layout, which is all a step can ask an object for. A walk took
// each such object for the first of them, so a `null` came out `undefined`; the
// last record `{ value: undefined, done: true }` is laid out there too, and where
// only that one could not be an element the walk stopped instead.
//
// A record of one absence is the other half: a `string | null` slot holds a null
// pointer, which only the record's own type calls `null` where the walk is over
// `string | null | undefined`.
//
//   annotated  the control: the three records as one `IteratorResult`
//   either     `undefined`, then `null`, of strings
//   numbers    the same, of numbers, `null` first
//   objects    the same, of objects
//   nullable   `null` alone, beside a last record laid out as it
//   anything   `unknown` elements: a value, a nullable string, both absences
//   nameless   nothing declared
//   missing    one record, whose `value` is a string or `undefined`
//   empty      one record, whose `value` is a string or `null`
type Maybe = string | null | undefined;

function word(value: unknown): string {
  if (value === null) return "null";
  if (value === undefined) return "undefined";
  return typeof value === "object" ? "object" : String(value);
}
function count(n: number): number {
  return Math.abs(Math.trunc(n)) % 6;
}
function orNull(at: number): string | null {
  return at === 1 ? "one" : null;
}
function orUndefined(at: number): string | undefined {
  return at === 1 ? "one" : undefined;
}

class Annotated implements Iterable<Maybe> {
  [Symbol.iterator](): Iterator<Maybe, any, "annotated" | undefined> {
    let at = 0;
    return {
      next(): IteratorResult<Maybe> {
        at++;
        if (at === 1) return { value: "a", done: false };
        if (at === 2) return { value: undefined, done: false };
        if (at === 3) return { value: null, done: false };
        return { value: undefined, done: true };
      },
    };
  }
}

export function annotated(n: number): string {
  let text = "";
  let left = count(n);
  for (const value of new Annotated()) {
    text += `${word(value)} `;
    if (left-- === 0) break;
  }
  const [a, b, c, d] = new Annotated();
  return `${text}${word(a)} ${word(b)} ${word(c)} ${word(d)}`;
}

class Either implements Iterable<Maybe> {
  [Symbol.iterator](): Iterator<Maybe, any, "either" | undefined> {
    let at = 0;
    return {
      next() {
        at++;
        if (at === 1) return { value: "a", done: false };
        if (at === 2) return { value: undefined, done: false };
        if (at === 3) return { value: null, done: false };
        return { value: undefined, done: true };
      },
    };
  }
}

export function either(n: number): string {
  let text = "";
  for (const value of new Either()) text += `${word(value)} `;
  let left = count(n);
  for (const value of new Either()) {
    text += `${word(value)} `;
    if (left-- === 0) break;
  }
  const [a, b, c, d] = new Either();
  const [, ...rest] = new Either();
  text += `${word(a)} ${word(b)} ${word(c)} ${word(d)} ${rest.length} `;
  for (const value of rest) text += `${word(value)} `;
  for (const value of Array.from(new Either())) text += `${word(value)} `;
  return text;
}

class Numbers implements Iterable<number | null | undefined> {
  [Symbol.iterator](): Iterator<number | null | undefined, any, "numbers" | undefined> {
    let at = 0;
    return {
      next() {
        at++;
        if (at === 1) return { value: null, done: false };
        if (at === 2) return { value: at, done: false };
        if (at === 3) return { value: undefined, done: false };
        return { value: undefined, done: true };
      },
    };
  }
}

export function numbers(n: number): string {
  let text = "";
  for (const value of new Numbers()) text += `${word(value)} `;
  const [a, b, c, d] = new Numbers();
  return `${text}${word(a)} ${word(b)} ${word(c)} ${word(d)} ${n}`;
}

interface Point {
  x: number;
}

class Objects implements Iterable<Point | null | undefined> {
  [Symbol.iterator](): Iterator<Point | null | undefined, any, "objects" | undefined> {
    let at = 0;
    const point: Point = { x: 4 };
    return {
      next() {
        at++;
        if (at === 1) return { value: undefined, done: false };
        if (at === 2) return { value: null, done: false };
        if (at === 3) return { value: point, done: false };
        return { value: undefined, done: true };
      },
    };
  }
}

export function objects(n: number): string {
  let text = "";
  let sum = n;
  for (const value of new Objects()) {
    text += `${word(value)} `;
    if (value) sum += value.x;
  }
  return `${text}${sum}`;
}

class Nullable implements Iterable<string | null> {
  [Symbol.iterator](): Iterator<string | null, any, "nullable" | undefined> {
    let at = 0;
    return {
      next() {
        at++;
        if (at === 1) return { value: "a", done: false };
        if (at === 2) return { value: null, done: false };
        return { value: undefined, done: true };
      },
    };
  }
}

export function nullable(n: number): string {
  let text = "";
  for (const value of new Nullable()) text += `${word(value)} `;
  let left = count(n);
  for (const value of new Nullable()) {
    text += value === null ? "none " : `${value.length} `;
    if (left-- === 0) break;
  }
  const [a, b] = new Nullable();
  const [c, ...rest] = new Nullable();
  return `${text}${word(a)} ${word(b)} ${word(c)} ${rest.length} ${word(rest[0])}`;
}

class Anything implements Iterable<unknown> {
  [Symbol.iterator](): Iterator<unknown, any, "anything" | undefined> {
    let at = 0;
    return {
      next() {
        at++;
        if (at === 1) return { value: "a", done: false };
        if (at < 4) return { value: orNull(at - 1), done: false };
        if (at === 4) return { value: at, done: false };
        if (at === 5) return { value: undefined, done: false };
        if (at === 6) return { value: null, done: false };
        return { value: undefined, done: true };
      },
    };
  }
}

export function anything(n: number): string {
  let text = "";
  for (const value of new Anything()) text += `${word(value)} `;
  const [a, b, c, d, e, f, g] = new Anything();
  text += `${word(a)} ${word(b)} ${word(c)} ${word(d)} ${word(e)} ${word(f)} ${word(g)}`;
  return `${text} ${n}`;
}

class Nameless {
  [Symbol.iterator]() {
    let at = 0;
    return {
      next() {
        at++;
        if (at === 1) return { value: "a", done: false as const };
        if (at === 2) return { value: undefined, done: false as const };
        if (at === 3) return { value: null, done: false as const };
        return { value: undefined, done: true as const };
      },
    };
  }
}

export function nameless(n: number): string {
  let text = "";
  for (const value of new Nameless()) text += `${word(value)} `;
  const [a, b, c, d] = new Nameless();
  return `${text}${word(a)} ${word(b)} ${word(c)} ${word(d)} ${n}`;
}

class Missing implements Iterable<Maybe> {
  [Symbol.iterator](): Iterator<Maybe, any, "missing" | undefined> {
    let at = 0;
    return {
      next() {
        at++;
        return { value: orUndefined(at), done: at > 3 };
      },
    };
  }
}

export function missing(n: number): string {
  let text = "";
  for (const value of new Missing()) text += `${word(value)} `;
  const [a, b, c, d] = new Missing();
  return `${text}${word(a)} ${word(b)} ${word(c)} ${word(d)} ${n}`;
}

class Empty implements Iterable<Maybe> {
  [Symbol.iterator](): Iterator<Maybe, any, "empty" | undefined> {
    let at = 0;
    return {
      next() {
        at++;
        return { value: orNull(at), done: at > 3 };
      },
    };
  }
}

export function empty(n: number): string {
  let text = "";
  for (const value of new Empty()) text += `${word(value)} `;
  const [a, b, c, d] = new Empty();
  return `${text}${word(a)} ${word(b)} ${word(c)} ${word(d)} ${n}`;
}
