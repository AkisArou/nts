// expect: `Entry` where `Weighed` is wanted
//
// Nothing reads an entry at the set's own type, but `heavier` reads it at the
// type it is passed at, by the position that type keeps `weight` at. `Entry`
// keeps it elsewhere, so the store is refused:
// `tests/programs/an-object-of-another-layout-kept-where-nothing-reads-it`
// holds the same stores with nothing read.

interface Entry {
  key: string;
  busy: boolean;
  weight: number;
}

interface Weighed {
  weight: number;
}

type Heavy = { readonly weight: number };

function heavier(one: Heavy, than: number): boolean {
  return one.weight > than;
}

export function passedOnAndRead(n: number): string {
  const held: Entry = { key: "k", busy: false, weight: n };
  const all = new Set<Weighed>();
  all.add(held);
  let out = "";
  for (const one of all) out += heavier(one, 3);
  return out;
}
