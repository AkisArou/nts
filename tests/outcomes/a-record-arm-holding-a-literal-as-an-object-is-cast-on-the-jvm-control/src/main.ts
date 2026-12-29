// run: check
// backend: jvm
//
// `a-record-arm-holding-a-literal-as-an-object-is-cast-on-the-jvm` with the
// literal's name declared `object`, the type its arm holds.

type Entry =
  | { kind: "number"; value: number }
  | { kind: "object"; value: object };

const shared: object = { id: 1 };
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
