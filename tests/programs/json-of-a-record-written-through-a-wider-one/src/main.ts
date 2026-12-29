// A `Record<string, number>` is a `Record<string, unknown>` too, and through
// that type any value is written to it. `JSON.stringify` of the first writes
// what the entry is, or stops by name: it once wrote a string's address as a
// number.
//
// Here the narrow type reads only entries of its own kind, whichever type
// wrote them, so every one is written.

function widen(table: Record<string, unknown>, key: string, value: unknown): void {
  table[key] = value;
}

export function numbers(n: number): string {
  const table: Record<string, number> = { a: n };
  widen(table, "z", n * 2);
  return JSON.stringify(table);
}

export function absences(n: number): string {
  const table: Record<string, number | null> = { a: n > 1 ? n : null };
  widen(table, "z", null);
  return JSON.stringify(table);
}

export function strings(n: number): string {
  const table: Record<string, string> = { a: "x" + n };
  widen(table, "z", "wide");
  return JSON.stringify(table);
}

/** The wider type writes each entry by its own kind. */
export function wide(n: number): string {
  const table: Record<string, number> = { a: n };
  const wider: Record<string, unknown> = table;
  widen(wider, "z", "wide");
  widen(wider, "y", n > 1);
  widen(wider, "x", [n]);
  return JSON.stringify(wider);
}

/** Control: nothing else writes it. */
export function control(n: number): string {
  const table: Record<string, boolean> = { a: n > 1, b: false };
  return JSON.stringify(table);
}
