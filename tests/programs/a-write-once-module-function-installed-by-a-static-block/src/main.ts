// The pattern `runtime/web-platform/src/core/abort-brand.ts` uses to keep
// `events.ts` independent of its `AbortSignal` subclass (PR #2): a
// module-scope `let` with a definite-assignment assertion holds the brand
// check, the class's static block installs it once, and callers go through
// the indirect name. The control is the direct form of the same check,
// imported rather than installed: tests/programs/a-brand-check-on-a-known-class.

import { isOps } from "./brand.ts";
import { Widget } from "./widget.ts";

export function run(seed: number): number {
  const w = new Widget();
  return (isOps(w) ? 1 : 0) + (isOps(seed) ? 10 : 0) + seed;
}
