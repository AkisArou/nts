// Indexed writes can append exactly at length. The reference-array guard
// exercises the counted append and the overwrite of an existing element.

/** Scalar elements grow, and must keep growing. */
export function growsANumberArray(n: number): number {
  const xs: number[] = [];
  xs[0] = n;
  xs[1] = n + 1;
  return xs[0] * 10 + xs[1];
}

/** Booleans too — the other element type that takes no reference count. */
export function growsABooleanArray(n: number): number {
  const flags: boolean[] = [];
  flags[0] = n > 0;
  flags[1] = n <= 0;
  return (flags[0] ? 10 : 0) + (flags[1] ? 1 : 0);
}

/** Past the end of a non-empty array, which is the same write one slot along. */
export function growsPastTheEnd(n: number): number {
  const xs = [9];
  xs[1] = n;
  return xs[0] * 10 + xs[1];
}

/** The same dense growth through the array method. */
export function growsAStringArrayByPushing(n: number): number {
  const xs: string[] = [];
  xs.push("ab");
  xs.push("cde");
  return xs[0].length * 10 + xs[1].length + n * 0;
}

/** An overwrite of a slot that *does* hold a reference, which must release it. */
export function overwritesACountedSlot(n: number): number {
  const xs: string[] = [];
  xs.push("ab");
  xs[0] = "cdef";
  return xs[0].length + n * 0;
}
