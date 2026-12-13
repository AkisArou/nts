// The interior runs are longer than the runtime's short-copy cutoff. Keeping
// a slice past the last use of its owner tests both the address and the edge.
function makeSlice(n: number, wide: boolean): string {
  const owner = (wide ? "<éΩabcdefghijklmnopqrstuvwxyz" : "<éabcdefghijklmnopqrstuvwxyz") + String(n | 0);
  return owner.slice(1, owner.length - 1);
}

export function freshRead(n: number, at: number): number {
  const first = String.fromCharCode((n | 0) & 0xffff);
  const fresh = first + "abcdef";
  return fresh.charCodeAt(at);
}

export function sliceRead(n: number, wide: boolean, at: number): number {
  const slice = makeSlice(n, wide);
  return slice.charCodeAt(at);
}

export function mixedJoin(n: number, sliced: boolean): number {
  const value = sliced ? makeSlice(n, false) : String.fromCharCode(n);
  return value.length + value.charCodeAt(0);
}

export function loopJoin(n: number): number {
  let value = String.fromCharCode(n);
  let sum = 0;
  for (let i = 0; i < 3; i++) {
    sum += value.length + value.charCodeAt(0);
    value = makeSlice(n + i, (i & 1) !== 0);
  }
  return sum;
}

export function erasedSlice(n: number): number {
  const values: unknown[] = [n, makeSlice(n, true)];
  const value = values[(n | 0) & 1];
  if (typeof value === "string") {
    return value.charCodeAt(0) + value.charCodeAt(1);
  }
  return 0;
}

class SlicePrinter {
  n: number;
  constructor(n: number) { this.n = n; }
  toString(): string { return makeSlice(this.n, true); }
}

class RaisingPrinter {
  toString(): string { throw 317; }
}

export function erasedPrinter(n: number): number {
  const values: unknown[] = [new SlicePrinter(n), new RaisingPrinter(), n];
  try {
    const value = String(values[(n >>> 0) % 3]);
    return value.length + value.charCodeAt(0) + value.charCodeAt(value.length - 1);
  } catch {
    return -1;
  }
}

export function caseFromSlice(n: number): number {
  const slice = makeSlice(n, false);
  const lower = slice.toLowerCase();
  const upper = slice.toUpperCase();
  return lower.length + lower.charCodeAt(1) + upper.length + upper.charCodeAt(upper.length - 1);
}

export function caseEscapes(text: string): string {
  return text.toUpperCase();
}
