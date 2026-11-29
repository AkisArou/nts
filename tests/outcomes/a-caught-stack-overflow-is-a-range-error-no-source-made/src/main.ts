// run: check
//
// A program whose only RangeError is the one a stack overflow throws: no
// source `new RangeError`, no builtin guard that makes one. Node prints 1,
// "true Maximum call stack size exceeded", 1 and "true true". Each caught
// value is tested for its class: by `instanceof`, by a cast, inside a handler
// of a recursion through a builtin's callback, and at module scope. Before
// #885 C ran until its time bound: with nothing that can raise, the first
// recursion is a tail call, which C makes a loop. With #885's first commit
// the class tests were decided before the stack checks gave the program the
// RangeError class, so C answered 2, "true The asserted native class does not
// match the value", 2 and "false false". The control makes a RangeError in
// the source, the one difference, and agreed then. The -llvm twin runs LLVM.
function inCatch(n: number): number {
  try {
    return inCatch(n + 1);
  } catch (e) {
    return e instanceof RangeError ? 1 : 2;
  }
}

function asError(n: number): string {
  try {
    return asError(n + 1);
  } catch (e) {
    return String(e instanceof Error) + " " + (e as Error).message;
  }
}

/** No named cycle: the recursion runs through an unnamed `sort` callback. */
let sorted = 0;
function throughSort(n: number, xs: number[]): number {
  try {
    xs.sort((a, b) => throughSort(n + 1, [a, b]) + a - b);
  } catch (e) {
    if (sorted === 0) sorted = e instanceof RangeError ? 1 : 2;
  }
  return 0;
}

function down(n: number): number {
  return n < 0 ? n : down(n + 1) + 1;
}

console.log(inCatch(0));
console.log(asError(0));
throughSort(0, [3, 1]);
console.log(sorted);
try {
  down(0);
} catch (e) {
  console.log(e instanceof Error, e instanceof RangeError);
}
