// run: check
// backend: jvm
//
// `outcomes/an-object-of-another-layout-read-from-a-widened-set-or-map`, on the JVM.
// A `Set` or a `Map` held at a wider type is given an object of another shape,
// and the narrow view then reads a field of it. TypeScript allows the wider
// binding without a cast. The read tests that the element is an object
// (`hir::claims`) and not which layout it has, so it takes `weight` at the
// place `Entry` keeps it: C and LLVM answer another field's bytes, and the JVM
// throws a ClassCastException. The value is compared here, so that an address
// does not enter the record.
//
// The control, `anEntryThroughTheWiderView`, differs in one thing: the wide
// binding is given an `Entry`.

interface Entry {
  key: string;
  busy: boolean;
  weight: number;
}

interface Other {
  weight: number;
  label: string;
}

export function anEntryThroughTheWiderView(n: number): string {
  const entries = new Set<Entry>();
  const wide: Set<{ weight: number }> = entries;
  const entry: Entry = { key: "k", busy: false, weight: n };
  wide.add(entry);
  let out = "";
  for (const held of entries) out += Object.is(held.weight, n) ? "match" : "mismatch";
  return out;
}

export function throughAWiderSet(n: number): string {
  const entries = new Set<Entry>();
  const wide: Set<{ weight: number }> = entries;
  const other: Other = { weight: n, label: "other" };
  wide.add(other);
  let out = "";
  for (const held of entries) out += Object.is(held.weight, n) ? "match" : "mismatch";
  return out;
}

export function throughASetOfUnknown(n: number): string {
  const entries = new Set<Entry>();
  const wide: Set<unknown> = entries;
  const other: Other = { weight: n, label: "other" };
  wide.add(other);
  let out = "";
  for (const held of entries) out += Object.is(held.weight, n) ? "match" : "mismatch";
  return out;
}

export function throughAWiderMap(n: number): string {
  const entries = new Map<string, Entry>();
  const wide: Map<string, { weight: number }> = entries;
  const other: Other = { weight: n, label: "other" };
  wide.set("a", other);
  let out = "";
  for (const held of entries.values()) out += Object.is(held.weight, n) ? "match" : "mismatch";
  return out;
}
