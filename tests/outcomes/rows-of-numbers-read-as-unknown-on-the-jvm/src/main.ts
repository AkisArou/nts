// run: check
// backend: jvm
//
// **A row of numbers read as a row of values answers what it holds.**
//
// `value as unknown[][]` over a `number[][]` names each row one of tagged values
// it does not hold. Its length and its elements are asked of the row itself, so
// they are what node says.
// The JVM holds a row of numbers in a class a row of values is not, and stops by
// name where it is read, as it threw a `ClassCastException` (#1961).
//
// The control types the rows as they are made. The same over rows of strings,
// which every backend answers, is
// tests/programs/a-row-read-as-unknown-keeps-its-own-slots.
function first(value: unknown): string {
  const rows = value as unknown[][];
  return `${rows.length} ${typeof rows[0]![0]} ${String(rows[0]![1])}`;
}

export function numbers(n: number): string {
  const rows: number[][] = [[n, 2], [3, 4]];
  return first(rows);
}

export function lengths(n: number): number {
  const rows: number[][] = [[n, 2], [3]];
  const value: unknown = rows;
  let sum = 0;
  for (const row of value as unknown[][]) sum += row.length;
  return sum;
}

export function numbersControl(n: number): string {
  const rows: number[][] = [[n, 2], [3, 4]];
  return `${rows.length} ${typeof rows[0]![0]} ${String(rows[0]![1])}`;
}
