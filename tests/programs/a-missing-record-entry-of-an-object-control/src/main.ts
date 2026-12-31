// The control of a-missing-record-entry-of-an-object: the same reads of the
// same records, whose types say what a missing key reads as. The checker asks
// for a `!` where a member is read without a test.

interface Cell {
  n: number;
}

class Counter {
  n: number;
  constructor(n: number) {
    this.n = n;
  }
  next(): number {
    this.n += 1;
    return this.n;
  }
}

type Cells = Record<string, Cell | undefined>;

const keys = ["a", "b", "z"];

function cells(seed: number): Cells {
  const rec: Cells = { a: { n: seed } };
  if (seed > 2) rec.b = { n: seed * 2 };
  return rec;
}

function caught(run: () => string): string {
  try {
    return run();
  } catch (error) {
    return error instanceof TypeError ? error.message : "another error";
  }
}

/** `===`, `!==`, `== null`, either way round. */
export function compared(seed: number): string {
  const rec = cells(seed);
  let text = "";
  for (const k of keys) {
    text += `${rec[k] === undefined} ${rec[k] !== undefined} ${rec[k] === null} ${undefined == rec[k]};`;
  }
  return text + (rec.z === undefined);
}

/** Truthiness, `typeof`, `??`, `||`, `&&` and `?.`. */
export function asked(seed: number): string {
  const rec = cells(seed);
  const made: Cell = { n: -1 };
  let text = "";
  for (const k of keys) {
    text += `${rec[k] ? 1 : 0}${!rec[k]} ${typeof rec[k]} ${(rec[k] ?? made).n} ${(rec[k] || made).n} ${rec[k]?.n};`;
    if (rec[k] && rec[k].n > 0) text += "+";
  }
  return text;
}

/** A name holding the entry, tested, in a closure, or replaced. */
export function held(seed: number): string {
  const rec = cells(seed);
  let text = "";
  for (const k of keys) {
    const cell = rec[k];
    const later = () => (cell === undefined ? "none" : String(cell.n));
    let found = rec[k];
    if (found === undefined) {
      found = { n: 100 };
      rec[k] = found;
    }
    text += `${later()} ${found.n} ${rec[k]!.n};`;
  }
  return text;
}

/** Reading a member of nothing, writing one and calling one. */
export function thrown(seed: number): string {
  const rec = cells(seed);
  const counters: Record<string, Counter | undefined> = { a: new Counter(seed) };
  const key = seed > 2 ? "a" : "z";
  return [
    caught(() => String(rec[key]!.n)),
    caught(() => {
      const cell = rec[key];
      return String(cell!.n);
    }),
    caught(() => String((rec[key]!.n = 4))),
    caught(() => String((rec[key]!.n += 4))),
    caught(() => String(rec.z!.n)),
    caught(() => String(counters[key]!.next())),
    caught(() => {
      const counter = counters[key];
      return String(counter!.next());
    }),
  ].join("; ");
}

/** A table of tables, and entries of other reference types. */
export function nested(seed: number): string {
  const tables: Record<string, Cells | undefined> = { a: cells(seed) };
  const lists: Record<string, number[] | undefined> = { a: [seed] };
  const steps: Record<string, ((n: number) => number) | undefined> = { a: (n) => n + seed };
  const names: Record<string, string | undefined> = { a: `s${seed}` };
  let text = "";
  for (const k of keys) {
    text += `${tables.a![k] === undefined} ${tables[k] === undefined} ${tables[k]?.b?.n} `;
    text += `${lists[k] === undefined} ${steps[k] === undefined} ${names[k] === undefined} ${names[k]};`;
    (lists[k] ??= []).push(seed);
    text += `${lists[k]!.length} ${steps[k]?.(1)};`;
  }
  return text + caught(() => String(tables.z!.a!.n));
}

/** An entry given to a place that takes any value, and to a function. */
export function passed(seed: number): string {
  const rec = cells(seed);
  const names: Record<string, string | undefined> = { a: `s${seed}` };
  const same = (one: unknown, other: unknown) => one === other;
  const isNone = (cell: Cell | undefined) => cell === undefined;
  let text = "";
  for (const k of keys) {
    const held: unknown = rec[k];
    text += `${held === undefined} ${typeof held} ${same(rec[k], undefined)} ${isNone(rec[k])} ${names[k]};`;
  }
  return text;
}

/** An entry whose type admits `null` is `null` or `undefined`, and says which. */
export function whichAbsence(seed: number): string {
  const rec: Record<string, Cell | null | undefined> = { a: { n: seed }, b: null };
  let text = "";
  for (const k of keys) {
    const cell = rec[k];
    text += `${rec[k] === undefined} ${rec[k] === null} ${typeof rec[k]} ${cell === undefined} ${cell === null} ${cell?.n ?? -1};`;
  }
  return text;
}

for (const seed of [1, 3]) {
  console.log(compared(seed));
  console.log(asked(seed));
  console.log(held(seed));
  console.log(thrown(seed));
  console.log(nested(seed));
  console.log(passed(seed));
  console.log(whichAbsence(seed));
}
