// A typed array held at module scope, read past its end by a program that
// handles the absence. The read answers `undefined`, as node's does; it must
// not stop the program, neither at a bounds check nor in a helper that takes
// only arrays. `nts_array_element` serves this read and knows a view.
//
// `inRange` is the control: the same read with an index that never misses.

const view = new Int32Array([3, 5, 7, 9]);

export function pastTheEnd(i: number): number {
  const v = view[i];
  return v === undefined ? -1 : v;
}

export function alwaysPast(n: number): number {
  const v = view[(n & 3) + 4];
  return v === undefined ? -1 : v;
}

export function inRange(n: number): number {
  const v = view[n & 3];
  return v === undefined ? -1 : v;
}
