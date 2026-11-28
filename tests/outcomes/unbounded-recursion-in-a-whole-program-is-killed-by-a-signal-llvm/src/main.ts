// run: check
// backend: llvm
//
// The LLVM twin of unbounded-recursion-in-a-whole-program-is-killed-by-a-signal
// (which runs C), named for the crash it guards against: before #885 both
// native backends died of SIGSEGV here. The control reaches the base case and
// prints 8. NaN never reaches it: node exits 1 with "RangeError: Maximum call
// stack size exceeded", and LLVM must leave the same stdout and exit 1.
function down(n: number): number {
  if (n < 1) return n;
  return down(n - 1) + 1;
}
console.log(down(8));
console.log(down(NaN));
