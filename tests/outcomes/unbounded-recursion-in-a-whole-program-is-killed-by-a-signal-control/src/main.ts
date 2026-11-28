// run: check
//
// The control of unbounded-recursion-in-a-whole-program-is-killed-by-a-signal:
// the same recursion, bounded on both calls, so every backend prints 8 and 64
// and exits 0, before #885 and after. Only `NaN` makes the other one unbounded.
function down(n: number): number {
  if (n < 1) return n;
  return down(n - 1) + 1;
}
console.log(down(8));
console.log(down(64));
