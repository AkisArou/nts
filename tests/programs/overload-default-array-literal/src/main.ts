// The implementation of an overloaded constructor with an array literal as a
// parameter's default, where the overloads declare the parameter more narrowly
// than the implementation does. It stands in `Blob`'s constructor
// (buffer/src/blob.ts), which `node:child_process` reaches through
// `node:buffer`.
//
// `countSingle` is the control: the same parameter and default under a single
// signature.

export class Token {
  n: number;
  constructor(n: number) {
    this.n = n;
  }
}

export class Holder {
  size: number;
  constructor();
  constructor(parts: readonly number[], opts?: { a?: number });
  constructor(parts: readonly number[] | Token = [], opts?: { a?: number }) {
    this.size = (parts instanceof Token ? parts.n : parts.length) + (opts?.a ?? 0);
  }
}

export function sizes(n: number): number {
  return new Holder().size * 100 + new Holder([n, n], { a: 1 }).size;
}

function countSingle(parts: readonly number[] | Token = []): number {
  if (parts instanceof Token) return parts.n;
  return parts.length;
}

export function control(n: number): number {
  return countSingle() * 100 + countSingle([n, n]) * 10 + countSingle(new Token(3));
}
