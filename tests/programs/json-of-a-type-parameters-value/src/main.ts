// `JSON.stringify` of a value whose type is a type parameter. `string | null`
// and `string | undefined` are one representation, and are written `null` and
// not at all: a copy of the function or class for each says which. One copy
// once served both, and followed the null pointer.
//
// The control states its types.

class Held<T> {
  readonly v: T;
  constructor(v: T) {
    this.v = v;
  }
  dump(): string {
    return JSON.stringify(this.v);
  }
  listed(): string {
    return JSON.stringify([this.v]);
  }
  whole(): string {
    return JSON.stringify(this);
  }
}

function text<T>(x: T): string {
  return JSON.stringify(x);
}

function wrapped<T>(x: T): string {
  return JSON.stringify({ x });
}

function list<T>(xs: T[]): string {
  return JSON.stringify(xs);
}

/** A copy made inside another copy. */
function through<T>(x: T): string {
  return wrapped(x) + list([x]);
}

export function present(n: number): string {
  return [
    new Held(n).dump(),
    new Held("s" + n).dump(),
    new Held(n > 1).dump(),
    new Held<number[] | null>([n]).dump(),
    new Held<string | undefined>("u" + n).dump(),
    new Held(new Held(n)).dump(),
  ].join();
}

export function nulls(n: number): string {
  const held: string | null = n > 2 ? "s" + n : null;
  const object: { a: number } | null = n > 2 ? { a: n } : null;
  return [
    new Held<string | null>(held).dump(),
    text<string | null>(held),
    text<{ a: number } | null>(object),
    wrapped<string | null>(held),
    list<string | null>([held]),
    through<string | null>(held),
  ].join();
}

export function undefineds(n: number): string {
  const held: string | undefined = n > 2 ? "s" + n : undefined;
  return [wrapped<string | undefined>(held), list<string | undefined>([held]), through<string | undefined>(held)].join();
}

export function listed(n: number): string {
  return [
    new Held<number[] | null>(n > 1 ? [n] : null).listed(),
    new Held<string | undefined>(n > 2 ? "s" : undefined).listed(),
  ].join();
}

export function whole(n: number): string {
  const held: string | undefined = n > 2 ? "s" + n : undefined;
  return new Held(n).whole() + new Held("s" + n).whole() + new Held<string | undefined>(held).whole();
}

export function control(n: number): string {
  const v: number[] | null = n > 1 ? [n] : null;
  const u: number[] | undefined = n > 1 ? [n] : undefined;
  return JSON.stringify(v) + JSON.stringify({ v, u }) + JSON.stringify([u]);
}
