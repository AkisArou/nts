// A record entry the program already proved is read without a test
// (`hir/present_entries.rs`): written at that key, tested, asked with `in`, or
// walked by its own keys. After those comes what ends or never makes the
// proof. `compiler/core/tests/present_entries.rs` counts the tests each
// function keeps; this program asks that every answer is node's.
//
// a-record-key-holding-nothing is this program with one key that exists and
// holds nothing.

interface Cell {
  n: number;
}

type Cells = Record<string, Cell>;

function caught(run: () => number): string {
  try {
    return String(run());
  } catch (error) {
    return error instanceof TypeError ? error.message : "another error";
  }
}

// Proved.

function written(rec: Cells, k: string): number {
  rec[k] = { n: 3 };
  return rec[k].n;
}

function lazy(rec: Cells, k: string): number {
  if (!rec[k]) rec[k] = { n: 3 };
  return rec[k].n;
}

function inside(rec: Cells, k: string): number {
  return k in rec ? rec[k].n : -1;
}

function filled(rec: Cells, k: string): number {
  if (!(k in rec)) rec[k] = { n: 3 };
  return rec[k].n;
}

function overKeys(rec: Cells): number {
  let sum = 0;
  for (const k of Object.keys(rec)) sum += rec[k].n;
  return sum;
}

function forIn(rec: Cells): number {
  let sum = 0;
  for (const k in rec) sum += rec[k].n;
  return sum;
}

class Store {
  cells: Cells = {};
  put(k: string, n: number): number {
    this.cells[k] = { n };
    return this.cells[k].n;
  }
  replaced(k: string, other: Cells): number {
    this.cells[k] = { n: 1 };
    this.cells = other;
    return this.cells[k].n;
  }
}

// Not proved: something ends it, or it was never one.

function removed(rec: Cells, k: string): number {
  rec[k] = { n: 2 };
  delete rec[k];
  return rec[k].n;
}

function removedByAnotherName(one: Cells, two: Cells, k: string): number {
  one[k] = { n: 2 };
  delete two[k];
  return one[k].n;
}

function removedByACall(rec: Cells, k: string, run: (rec: Cells) => void): number {
  rec[k] = { n: 1 };
  run(rec);
  return rec[k].n;
}

function removedInTheWalk(rec: Cells): number {
  let sum = 0;
  for (const k of Object.keys(rec)) {
    delete rec.b;
    sum += rec[k].n;
  }
  return sum;
}

function anotherKey(rec: Cells, keys: string[]): number {
  let sum = 0;
  let k = keys[0];
  rec[k] = { n: 5 };
  for (let i = 1; i <= keys.length; i++) {
    sum += rec[k].n;
    k = keys[i % keys.length];
  }
  return sum;
}

function eitherKey(rec: Cells, k: string, other: string): number {
  if (k in rec || other in rec) return rec[k].n;
  return -1;
}

function theOtherArm(rec: Cells, k: string): number {
  if (k in rec) return 0;
  return rec[k].n;
}

function aKeyOfItsOwn(rec: Cells): number {
  const keys = Object.keys(rec);
  keys.push("zz");
  let sum = 0;
  for (const k of keys) sum += rec[k].n;
  return sum;
}

function two(): Cells {
  return { a: { n: 1 }, b: { n: 2 } };
}

function made(): Cells {
  const rec = two();
  rec.c = { n: 8 };
  return rec;
}

const store = new Store();
const shared: Cells = {};
const runs: (() => number)[] = [
  () => written({}, "k"),
  () => lazy({}, "k"),
  () => lazy(two(), "b"),
  () => inside(made(), "a"),
  () => inside(made(), "c"),
  () => inside(made(), "z"),
  () => filled({}, "k"),
  () => filled(made(), "c"),
  () => overKeys(two()),
  () => overKeys(made()),
  () => forIn(two()),
  () => forIn(made()),
  () => store.put("a", 4),
  () => store.replaced("a", {}),
  () => store.replaced("a", two()),
  () => removed(two(), "a"),
  () => removedByAnotherName(shared, shared, "k"),
  () => removedByAnotherName({}, {}, "k"),
  () => removedByACall({}, "k", (rec) => void delete rec.k),
  () => removedByACall({}, "k", (rec) => void delete rec.a),
  () => removedInTheWalk(two()),
  () => anotherKey({}, ["a", "b"]),
  () => anotherKey(two(), ["a", "b"]),
  () => eitherKey(two(), "z", "a"),
  () => theOtherArm({}, "k"),
  () => aKeyOfItsOwn(two()),
];
for (const run of runs) console.log(caught(run));
