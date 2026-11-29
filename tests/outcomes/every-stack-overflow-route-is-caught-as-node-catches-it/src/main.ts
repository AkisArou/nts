// run: check
//
// Every caught route of tests/programs/a-stack-overflow-is-a-catchable-range-error
// run unbounded, as a whole program, so `nts check` compares C's stdout and exit
// status with node's. The programs fixture runs only the bounded calls, which are
// the control, because the JVM ends an overflow with StackOverflowError (#1141).
// Before #885 C stopped at the first overflow, with status 134 and "the call
// stack is exhausted". The -llvm twin runs the same program on LLVM.
import {
  asynchronous,
  overflows,
  overflowsInHandlers,
} from "../../../programs/a-stack-overflow-is-a-catchable-range-error/src/cases.ts";

console.log(overflows());
console.log(overflowsInHandlers());
asynchronous(8);
asynchronous(NaN);
