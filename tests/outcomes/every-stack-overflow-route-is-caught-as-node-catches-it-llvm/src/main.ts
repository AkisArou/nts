// run: check
// backend: llvm
//
// The LLVM twin of every-stack-overflow-route-is-caught-as-node-catches-it: every caught route of
// tests/programs/a-stack-overflow-is-a-catchable-range-error run unbounded, as
// a whole program, its stdout and exit status compared with node's on LLVM.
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
