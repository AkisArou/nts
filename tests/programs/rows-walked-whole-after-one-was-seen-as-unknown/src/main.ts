// What walks an array's rows whole -- a text, JSON, a copy, a sort -- reads each
// row by what the row holds, and one row of a `number[][]` may be an `unknown[]`
// too. The control writes only numbers through a second `number[]` name.
//
// JSON is given rows that hold numbers: one that holds something else stops by
// name (`tests/outcomes/json-of-a-row-another-kind-was-stored-in`).

function store(row: number[], at: number, value: unknown): void {
  const wide: unknown[] = row;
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
  store(rows[0], 1, "written");
  return `${rows.join("/")} ${String(rows)} ${rows}`;
}

export function concatenated(seed: number): string {
  const rows: number[][] = [[seed, 1.5], [2]];
  store(rows[0], 1, "written");
  return kinds(rows.concat([[seed, 3]]));
}

export function sorted(seed: number): string {
  const rows: number[][] = [[seed, 1.5], [2], [1, 2, 3]];
  store(rows[0], 1, "written");
  rows.sort((one, other) => one.length - other.length);
  return kinds(rows);
}

export function copied(seed: number): string {
  const rows: number[][] = [[seed, 1.5], [2]];
  store(rows[0], 1, "written");
  return `${kinds(Array.from(rows))} ${kinds([Array.from(rows[0])])} ${kinds([...rows])}`;
}

export function listed(seed: number): string {
  const row: number[] = [seed, 1.5];
  store(row, 1, "written");
  return `${kinds(Object.values({ row }))} ${Object.entries({ row }).join("|")}`;
}
