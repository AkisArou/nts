// Constants another module publishes by an export list. A folded constant
// needs no storage, except that readers outside its module can name it: the
// list publishes it as `export const` does, and it lost its global (#1803).
// `compiler/core/tests/module_evaluation.rs` checks the global itself.

import { ABSENT, COUNT, DOUBLE, READY } from "./values.ts";
import * as values from "./values.ts";

export function named(n: number): number {
  return n * COUNT + DOUBLE;
}

export function throughTheNamespace(n: number): number {
  return values.COUNT - n + values.bump(n);
}

export function others(n: number): string {
  return `${READY} ${ABSENT === null} ${n}`;
}

export { COUNT } from "./values.ts";
