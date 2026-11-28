// The bounded runs of every route are the control, compared with node on all
// backends. The overflowing runs need a native stack check, so both native
// emitters run them in `compiler/codegen/llvm/tests/agrees_with_c.rs`.
// Translating the JVM's StackOverflowError to RangeError belongs to #1141.
export { bounded } from "./cases.ts";
