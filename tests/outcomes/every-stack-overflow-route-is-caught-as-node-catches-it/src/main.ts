// run: check
//
// Every caught route of tests/programs/a-stack-overflow-is-a-catchable-range-error
// run unbounded, as a whole program, so `nts check` compares C's stdout and exit
// status with node's. The programs fixture runs only the bounded calls, which are
// the control, because the JVM ends an overflow with StackOverflowError (#1141).
// Before #885 C stopped at the first overflow, with status 134 and "the call
// stack is exhausted". The -llvm twin runs the same program on LLVM.
//
// `cases.ts` is a byte-identical copy of the programs fixture's: an outcomes
// fixture is its own `src/` (tooling/conformance/outcomes-project.ts copies
// only that), so an import reaching outside it does not resolve once the
// fixture is materialised.
import { asynchronous, overflows, overflowsInHandlers } from "./cases.ts";

console.log(overflows());
console.log(overflowsInHandlers());
asynchronous(8);
asynchronous(NaN);
