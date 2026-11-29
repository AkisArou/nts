// run: check
//
// A program whose only RangeError is the one a stack overflow throws, and
// which prints the caught value: by a template, `String`, `+`, and its
// fields through `instanceof` and a cast. Node prints
// "RangeError: Maximum call stack size exceeded" five times among them.
// Before #885 C and LLVM ran until their time bound. After the first round
// of #885's review the class tests saw the RangeError and the printer did
// not: lowering decided each class's `toString` from the layouts at its end,
// the stack checks laid RangeError out later, and C and LLVM stopped with
// status 134, "String() of `RangeError`, whose type says nothing about how it
// prints". The control makes a RangeError in the source, the one difference,
// and agreed with node then. The -llvm twin runs LLVM.
let caught: unknown = null;

function deeper(n: number): number {
  try {
    return deeper(n + 1);
  } catch (e) {
    if (caught === null) caught = e;
    return 0;
  }
}

deeper(0);
console.log(`${caught}`);
console.log(String(caught));
console.log("" + caught);
console.log(typeof caught);
console.log(caught instanceof Error ? caught.name + ": " + caught.message : "not an Error");
console.log(caught instanceof TypeError, caught instanceof RangeError);
const error = caught as Error;
console.log(error.name + " " + error.message.length + " " + (error.cause === undefined));
