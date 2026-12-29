// run: check
// backend: jvm
//
// A union told apart by `kind`, one arm of which holds an `object`. The record
// `{ kind: "object", value: shared }` is laid out by the type of `shared`, a
// class of its own, and reading `value` in that arm casts it to the arm's: a
// `ClassCastException`. C and LLVM answer as node does. The control declares
// `shared` an `object`. Issue #1870.

type Entry =
  | { kind: "number"; value: number }
  | { kind: "object"; value: object };

const shared = { id: 1 };
const entries: Entry[] = [
  { kind: "number", value: 1 },
  { kind: "object", value: shared },
];

function same(left: Entry, right: Entry): boolean {
  switch (left.kind) {
    case "number":
      return right.kind === "number" && left.value === right.value;
    case "object":
      return right.kind === "object" && left.value === right.value;
  }
}

export function compared(seed: number): string {
  let out = `${seed}`;
  for (const left of entries) for (const right of entries) out += same(left, right) ? "T" : "F";
  return out;
}
