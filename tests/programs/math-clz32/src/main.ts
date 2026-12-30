// `Math.clz32` counts leading zero bits after ToUint32.

const EDGES = [0, -0, 1, -1, 0.5, -0.5, 2, 2 ** 28, 2 ** 31, 2 ** 32, 2 ** 32 + 1, -(2 ** 31), 1e300, Infinity, -Infinity, NaN];

/** Exact: the leading zeros of ToUint32. */
export function leadingZeros(x: number): number {
  return Math.clz32(x);
}

/** The control: the same count, one shift at a time. */
export function counted(x: number): number {
  let bits = x >>> 0;
  let zeros = 32;
  while (bits !== 0) {
    bits >>>= 1;
    zeros -= 1;
  }
  return zeros;
}

/** Every edge, whose answers are the same on every engine. */
export function edges(at: number): number {
  const value = EDGES[(at >>> 0) % EDGES.length] ?? 0;
  return Math.clz32(value);
}
