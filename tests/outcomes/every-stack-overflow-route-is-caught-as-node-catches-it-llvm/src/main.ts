// run: check
// backend: llvm
//
// The LLVM twin of every-stack-overflow-route-is-caught-as-node-catches-it: every caught route of
// tests/programs/a-stack-overflow-is-a-catchable-range-error run unbounded, as
// a whole program, its stdout and exit status compared with node's on LLVM.
import {
  asynchronous,
  overflows,
  overflowsInHandlers,
} from "../../../programs/a-stack-overflow-is-a-catchable-range-error/src/cases.ts";

console.log(overflows());
console.log(overflowsInHandlers());
asynchronous(8);
asynchronous(NaN);
