// The control: the same parses in plain functions, which are compiled once.

interface Row {
  id: number;
  tags: string[];
}

let last: Row = { id: 0, tags: [] };

function declaredRow(prefix: string, text: string): string {
  const row: Row = JSON.parse(text);
  return prefix + row.id + row.tags.join("+");
}

function total(rows: number[]): number {
  let sum = 0;
  for (const value of rows) sum += value;
  return sum;
}

function heldRows(prefix: string, text: string): string {
  const rows = JSON.parse(text);
  return prefix + total(rows);
}

function storedRow(text: string): Row {
  last = JSON.parse(text);
  return last;
}

// The numeric case pool includes NaN, which is not a JSON number.
function whole(n: number): number {
  return Number.isFinite(n) ? n | 0 : 0;
}

const row = (n: number): string => `{"id":${whole(n)},"tags":["a","b${n}"]}`;

export function declared(n: number): string {
  return declaredRow("store", row(n)) + " " + declaredRow("shelf", row(n + 1));
}

export function held(n: number): string {
  const text = `[${whole(n)},4,5]`;
  return heldRows("store", text) + " " + heldRows("shelf", text);
}

export function stored(n: number): string {
  storedRow(row(n));
  return last.id + last.tags.join();
}
