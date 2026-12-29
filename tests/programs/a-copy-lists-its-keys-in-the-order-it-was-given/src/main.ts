// The keys of a copy in the order its literal first gives each: a spread's in
// the order of its source, then the written ones that are new. The checker's
// type of such a literal has the written ones first, and its layout had too.
//
// The control writes the same objects without a spread.

type Row = { id: number; label: string; done: boolean };

interface Placed {
  z: number;
  y: number;
  x: number;
}

function source(n: number): { a: number; b: string; c: number } {
  return { a: n, b: `b${n}`, c: n + 1 };
}

function rowKeys(row: Row): string {
  return Object.keys(row).join();
}

export function control(n: number): string {
  const whole = { m: n, k: "k", l: n + 1 };
  return `${Object.keys(whole).join()} ${JSON.stringify(whole)}`;
}

export function overridden(n: number): string {
  const copy = { ...source(n), a: 9, e: n, c: 7, d: "d" };
  return `${Object.keys(copy).join()} ${Object.values(copy).join()} ${JSON.stringify(copy)}`;
}

export function writtenFirst(n: number): string {
  const copy = { f: n, ...source(n), g: true };
  let walked = "";
  for (const key in copy) walked += `${key} `;
  return `${walked}${JSON.stringify(copy)}`;
}

export function ofACopy(n: number): string {
  const once = { ...source(n), h: n };
  const twice = { i: "i", ...once, j: n };
  return `${Object.entries(twice).length} ${Object.keys(twice).join()} ${JSON.stringify(twice)}`;
}

export function twoSpreads(n: number): string {
  const left = { p: n, q: "q" };
  const right = { q: "r", o: n + 1 };
  const copy = { ...left, ...right, n };
  return `${Object.keys(copy).join()} ${JSON.stringify([copy, copy])}`;
}

export function indices(n: number): string {
  const copy = { ...source(n), 2: "two", 1: n };
  return `${Object.keys(copy).join()} ${JSON.stringify(copy)}`;
}

export function atADeclaredType(n: number): string {
  const part = { label: `l${n}`, done: n > 1 };
  const row: Row = { ...part, id: n };
  return `${rowKeys(row)} ${rowKeys({ ...row, done: true })} ${JSON.stringify(row)} ${row.id}${row.label}`;
}

export function atAnInterface(n: number): string {
  const made: Placed[] = [];
  for (let i = 0; i < 2; i += 1) {
    const at = { x: n + i, y: i };
    made.push({ ...at, z: n });
  }
  return `${JSON.stringify(made)} ${made.map((one) => one.x + one.y * one.z).join()}`;
}

for (const n of [0, 3]) {
  console.log(control(n));
  console.log(overridden(n));
  console.log(writtenFirst(n));
  console.log(ofACopy(n));
  console.log(twoSpreads(n));
  console.log(indices(n));
  console.log(atADeclaredType(n));
  console.log(atAnInterface(n));
}
