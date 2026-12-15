// expect: NTS1001 an unannotated `let` whose paths join holding an opaque C pointer and a number, which no one storage holds
//
// An unannotated `let` (TypeScript's evolving declaration) whose values have
// no one representation, so its join stays refused by name. Its storage is
// the representation of the union its reads see (`FuncBuilder::evolving_storage`),
// and `Thing | number` has none: a C pointer with no tag cannot go in the
// erased value beside a number. The merge's arms then carry two
// representations, and no type for its parameter would hold both. The rows
// that have a storage are `tests/programs/awfy-evolving-let-abstract-null`,
// each beside its annotated control.
//
// Control, one difference: `numberOnBothArms` writes a number where the
// subject writes the pointer, so every read and write is a number, and it
// lowers.
import { thing_make } from "host";

export function pointerOrNumber(seed: number): number {
  let x;
  if (seed > 3) {
    x = thing_make();
  } else {
    x = seed;
  }
  return typeof x === "number" ? x : 0;
}

export function numberOnBothArms(seed: number): number {
  let x;
  if (seed > 3) {
    x = seed + 1;
  } else {
    x = seed;
  }
  return typeof x === "number" ? x : 0;
}
