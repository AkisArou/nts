// run: check
// A whole program -- it exports nothing, so `nts check` runs it once on each
// side and compares its stdout and exit status. The control reaches the base
// case and prints 8. NaN never reaches it. Node then exits 1 with
// "RangeError: Maximum call stack size exceeded". C and LLVM must leave the
// same stdout and exit with status 1. The JVM exits 1 with StackOverflowError
// (#1141). The native codegen test also checks stderr.
function down(n: number): number {
  if (n < 1) return n;
  return down(n - 1) + 1;
}
console.log(down(8));
console.log(down(NaN));
