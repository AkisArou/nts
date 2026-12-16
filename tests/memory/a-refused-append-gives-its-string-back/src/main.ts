// An append past the string limit refuses before it allocates, and the string
// it was handed is given back as a written append gives it back: the append
// consumes `s`, nothing reads `s` after the throw, and nothing leaks.
//
// `HALF` is shared, so `s` is a fresh string of its own: `HALF + tail`, one
// unit more than half the limit, read once so that it is made before the
// append rather than folded into one copy with it. `s += HALF` would make
// 536,870,893 units, past node's 536,870,888, and throws a RangeError.

const HALF = "x".repeat(268435446);

export function work(seed: number): number {
  let s = HALF + String.fromCharCode(96 + seed);
  if (s.charCodeAt(s.length - 1) !== 96 + seed) {
    return -1;
  }
  try {
    s += HALF;
    return s.length;
  } catch (error) {
    return error instanceof RangeError ? 1 : 0;
  }
}
