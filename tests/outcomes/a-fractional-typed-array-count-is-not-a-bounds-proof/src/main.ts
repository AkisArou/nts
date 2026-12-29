// run: check
// `new Uint8Array(3.5)` has three elements. The bounds analysis took the count
// the program wrote for the view's length, so an index of 3 was below 3.5, its
// check was removed, and the read answered whatever byte followed the buffer.
//
// The count is converted by `ToIndex` before the view is made, so the check
// stays. The read past the end declines, as every checked read of a number does
// (tests/outcomes/a-read-past-the-end-of-an-array-aborts), where node answers
// `undefined`.
//
// Control, one difference: the lengths and the reads in range agree with node in
// tests/programs/a-typed-array-of-a-fractional-count.
export function pastTheEnd(n: number): string {
  const bytes = new Uint8Array(3.5);
  let text = `${n === n}`;
  for (let i = 0; i <= 3; i++) {
    text += ` ${bytes[i]}`;
  }
  return text;
}
