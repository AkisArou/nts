// An object literal written into a union of records is built at the member
// its discriminant selects. Every member here declares `kind` and `value`, so
// the keys alone admit all of them; `kind` picks one. Built at its own type
// instead, `{ kind: "object", value: box }` held `value` as a pointer to a
// `{ id }` where its member holds an erased value, and reading it back in the
// member's arm cast one layout to the other: a ClassCastException on the JVM,
// and an erased value read out of a pointer slot on C. Each context a literal
// can be written into a union from is here: an array element, a declaration,
// a `return`, an argument and an assignment. The control is the same program
// with `box` declared `object`, so the literal's own type is its member's.

type Entry =
  | { kind: "number"; value: number }
  | { kind: "string"; value: string }
  | { kind: "flag"; value: boolean }
  | { kind: "object"; value: object };

function same(left: Entry, right: Entry): boolean {
  switch (left.kind) {
    case "number": return right.kind === "number" && left.value === right.value;
    case "string": return right.kind === "string" && left.value === right.value;
    case "flag": return right.kind === "flag" && left.value === right.value;
    case "object": return right.kind === "object" && left.value === right.value;
  }
}

function describe(entry: Entry): string {
  switch (entry.kind) {
    case "number": return "n" + entry.value;
    case "string": return "s" + entry.value;
    case "flag": return entry.value ? "t" : "f";
    case "object": return "o" + typeof entry.value;
  }
}

function table(entries: Entry[]): string {
  let text = "";
  for (const left of entries) for (const right of entries) text += same(left, right) ? "T" : "F";
  return text;
}

function returned(seed: number): Entry {
  const box = { id: seed };
  return { kind: "object", value: box };
}

function passed(entry: Entry, box: object): string {
  return describe(entry) + (entry.kind === "object" && entry.value === box ? "=" : "!");
}

export function elements(seed: number): string {
  const box = { id: seed };
  const entries: Entry[] = [{ kind: "number", value: seed }, { kind: "string", value: "" + seed }, { kind: "flag", value: seed > 0 }, { kind: "object", value: box }, { kind: "object", value: box }, { kind: "object", value: { id: seed } }];
  return table(entries);
}

export function declared(seed: number): string {
  const box = { id: seed };
  const entry: Entry = { kind: "object", value: box };
  const other: Entry = { kind: "number", value: seed };
  return describe(entry) + describe(other) + (same(entry, entry) ? "T" : "F") + (same(entry, other) ? "T" : "F");
}

export function fromReturn(seed: number): string {
  const entry = returned(seed);
  return describe(entry) + (same(entry, entry) ? "T" : "F") + (same(entry, returned(seed)) ? "T" : "F");
}

export function asArgument(seed: number): string {
  const box = { id: seed };
  return passed({ kind: "object", value: box }, box) + passed({ kind: "flag", value: seed > 1 }, box);
}

export function assigned(seed: number): string {
  const box = { id: seed };
  let entry: Entry = { kind: "number", value: seed };
  const before = describe(entry);
  entry = { kind: "object", value: box };
  return before + describe(entry) + (entry.kind === "object" && entry.value === box ? "=" : "!");
}

export function elementsControl(seed: number): string {
  const box: object = { id: seed };
  const entries: Entry[] = [{ kind: "number", value: seed }, { kind: "string", value: "" + seed }, { kind: "flag", value: seed > 0 }, { kind: "object", value: box }, { kind: "object", value: box }, { kind: "object", value: { id: seed } as object }];
  return table(entries);
}

export function declaredControl(seed: number): string {
  const box: object = { id: seed };
  const entry: Entry = { kind: "object", value: box };
  const other: Entry = { kind: "number", value: seed };
  return describe(entry) + describe(other) + (same(entry, entry) ? "T" : "F") + (same(entry, other) ? "T" : "F");
}
