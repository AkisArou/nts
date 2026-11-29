// The bounded runs of every route are the control, compared with node on all
// backends. The overflowing runs need a native stack check, so they are
// compared with node on C and LLVM by
// tests/outcomes/every-stack-overflow-route-is-caught-as-node-catches-it and its
// -llvm twin, and their stderr in `compiler/codegen/llvm/tests/agrees_with_c.rs`.
// Translating the JVM's StackOverflowError to RangeError belongs to #1141.
export { bounded } from "./cases.ts";
