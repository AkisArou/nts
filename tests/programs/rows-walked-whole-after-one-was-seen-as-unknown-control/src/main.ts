// The control of `rows-walked-whole-after-one-was-seen-as-unknown`: the rows are
// written through a second name, and only ever as numbers.

function store(row: number[], at: number, value: number): void {
  const wide: number[] = row;
  wide[at] = value;
}

function kinds(rows: number[][]): string {
  return rows.map((row) => row.map((item) => `${typeof item}:${item}`).join()).join(";");
}

export function stringified(seed: number): string {
  const rows: number[][] = [[seed, 1.5], [2]];
  store(rows[0], 1, 4);
  return JSON.stringify(rows);
}

export function stringifiedInAField(seed: number): string {
  const box: { items: number[]; name: string } = { items: [seed, 1.5], name: "box" };
  store(box.items, 1, 4);
  return JSON.stringify(box);
}

export function joined(seed: number): string {
  const rows: number[][] = [[seed, 1.5], [2]];
  store(rows[0], 1, 4.5);
  return `${rows.join("/")} ${String(rows)} ${rows}`;
}

export function concatenated(seed: number): string {
  const rows: number[][] = [[seed, 1.5], [2]];
  store(rows[0], 1, 4.5);
  return kinds(rows.concat([[seed, 3]]));
}

export function sorted(seed: number): string {
  const rows: number[][] = [[seed, 1.5], [2], [1, 2, 3]];
  store(rows[0], 1, 4.5);
  rows.sort((one, other) => one.length - other.length);
  return kinds(rows);
}

export function copied(seed: number): string {
  const rows: number[][] = [[seed, 1.5], [2]];
  store(rows[0], 1, 4.5);
  return `${kinds(Array.from(rows))} ${kinds([Array.from(rows[0])])} ${kinds([...rows])}`;
}

export function listed(seed: number): string {
  const row: number[] = [seed, 1.5];
  store(row, 1, 4.5);
  return `${kinds(Object.values({ row }))} ${Object.entries({ row }).join("|")}`;
}
