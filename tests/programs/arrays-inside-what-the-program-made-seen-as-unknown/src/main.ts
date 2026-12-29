// Arrays held inside something else -- rows, a field, an optional parameter, an
// exported binding's object -- that the program also writes as `unknown[]`.
// Everything here is made and read by the program, so the arrays can hold any
// value. This is the control of `tests/refusals/rows-a-host-fills-seen-as-unknown`
// and its five siblings, where a host makes or reads the same shapes.

export function throughRows(seed: number): string {
  const rows = answered(seed);
  return `${nested(rows)} ${rows.map((row) => row.map((item) => typeof item).join()).join(";")}`;
}

function nested(rows: number[][]): number {
  const wide: unknown[] = rows[0];
  wide[0] = "written";
  return rows.length;
}

function answered(seed: number): number[][] {
  const row: number[] = [seed, 2];
  const wide: unknown[] = row;
  wide[1] = `made${seed}`;
  return [row, [seed]];
}

export function throughAField(seed: number): string {
  const box = { items: [seed, seed + 1] };
  const count = field(box);
  return `${count} ${box.items.map((item) => typeof item).join()} ${box.items[1] + 1}`;
}

function field(box: { items: number[] }): number {
  const wide: unknown[] = box.items;
  wide[0] = "written";
  return box.items.length;
}

export function throughAnOptional(seed: number): string {
  const items: number[] = [seed, seed + 1];
  const none = optional(undefined);
  return `${none} ${optional(seed > 1000 ? undefined : items)} ${typeof items[0]} ${items[1]}`;
}

function optional(items: number[] | undefined): number {
  if (items === undefined) return 0;
  const wide: unknown[] = items;
  wide[0] = "written";
  return items.length;
}

const table: { rows: number[] } = { rows: [1, 2] };

export function throughABinding(seed: number): string {
  const wide: unknown[] = table.rows;
  wide[0] = `kept${seed}`;
  const text = `${table.rows.length} ${typeof table.rows[0]} ${table.rows[1]}`;
  table.rows[0] = seed;
  return `${text} ${table.rows[0]}`;
}

export async function throughAPromise(seed: number): Promise<string> {
  const items: number[] = [seed, seed + 1];
  const box = { items };
  const count = await awaited(Promise.resolve(box));
  return `${count} ${typeof items[0]} ${items[1]}`;
}

async function awaited(later: Promise<{ items: number[] }>): Promise<number> {
  const { items } = await later;
  const wide: unknown[] = items;
  wide[0] = "written";
  return items.length;
}

// A table and a promise of the runtime's hold an array as they are given it.
export async function throughTheRuntime(seed: number): Promise<string> {
  const table = new Map<string, number[]>();
  table.set("kept", [seed, 2]);
  const kept = table.get("kept");
  if (kept !== undefined) {
    const wide: unknown[] = kept;
    wide[0] = "written";
  }
  const rows = await Promise.all([made(seed), made(seed + 5)]);
  const wide: unknown[] = rows[0];
  wide[1] = true;
  const kinds = rows.map((row) => row.map((item) => typeof item).join()).join(";");
  return `${table.get("kept")?.map((item) => typeof item).join()} ${kinds} ${rows[1][1]}`;
}

async function made(seed: number): Promise<number[]> {
  return [seed, seed + 1];
}
