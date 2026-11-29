// Benchmark rows whose native count is known not to be a function of the
// binary alone (docs/workflow.md, "After landing: the full check", native
// counts). A declared row that moves past its band is named unsteady with
// its issue and keeps its base row, on every backend, even when its repeat
// agrees: two counts can land in the same mode that is not the base's. Each
// entry names the open issue whose fix makes the count deterministic, and
// that fix removes the entry. It is not part of the count driver's identity,
// so adding or removing one leaves every row's record comparable.
import type { KnownUnsteady } from "../records/native-counts.ts";

export const KNOWN_UNSTEADY: ReadonlyMap<string, KnownUnsteady> = new Map([
  ["benchmarks/cases/symbol-keyed-map", { issue: 1178, why: "its map hashes symbol keys by address, so its work depends on where the allocator places them" }],
]);
