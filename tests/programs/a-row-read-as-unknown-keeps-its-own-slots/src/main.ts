// **A row is held to its type only where something reads its slots.**
//
// `u as unknown[][]` over a `string[][]` gives rows of strings under the name of
// rows of values. Each was checked where it was read, so asking one its length,
// joining it or reading an element, which asks the row itself, stopped by name
// (#1961). What reads or writes no slot under the row's type is no claim about
// one. The same holds of an array handed to a function that needs none.
//
//   lengths, joined, elements   what a row answers whatever it holds
//   handed                      to a function that asks its length, and to one
//                               that hands it on, or erases it again
//   whole                       an array of either kind, for its length
//   controls                    the rows typed as they are made
//
// Rows of numbers are of another class on the JVM, which stops by name:
// tests/outcomes/rows-of-numbers-read-as-unknown-on-the-jvm.
function rows(n: number): string[][] {
  const made: string[][] = [];
  for (let i = 0; i < (n & 3) + 1; i++) {
    const row: string[] = [];
    for (let j = 0; j <= i; j++) row.push(`${i}${j}`);
    made.push(row);
  }
  return made;
}

function lengthsOf(value: unknown): number {
  let sum = 0;
  for (const row of value as unknown[][]) sum += row.length;
  return sum;
}

export function lengths(n: number): number {
  return lengthsOf(rows(n));
}

export function lengthsControl(n: number): number {
  let sum = 0;
  for (const row of rows(n)) sum += row.length;
  return sum;
}

function joinedOf(value: unknown): string {
  let text = "";
  for (const row of value as unknown[][]) text += `${row.join("-")};`;
  return text;
}

export function joined(n: number): string {
  return joinedOf(rows(n));
}

function elementsOf(value: unknown): string {
  const all = value as unknown[][];
  return `${all.length} ${typeof all[0]![0]} ${String(all[0]![0])}`;
}

export function elements(n: number): string {
  return elementsOf(rows(n));
}

export function elementsControl(n: number): string {
  const all = rows(n);
  return `${all.length} ${typeof all[0]![0]} ${String(all[0]![0])}`;
}

function long(row: unknown[]): number {
  return row.length;
}

function onward(row: unknown[], times: number): number {
  return times === 0 ? long(row) : onward(row, times - 1);
}

function again(row: unknown[]): string {
  const value: unknown = row;
  return (value as string[]).join("+");
}

function handedOf(value: unknown): string {
  let text = "";
  for (const row of value as unknown[][]) text += `${onward(row, 2)}${again(row)};`;
  return text;
}

export function handed(n: number): string {
  return handedOf(rows(n));
}

function longStrings(all: string[]): number {
  return all.length;
}

function wholeOf(value: any): number {
  return longStrings(value as string[]);
}

export function whole(n: number): string {
  const mixed: any[] = [];
  for (let i = 0; i < (n & 3); i++) mixed.push(i, "s");
  const strings: string[] = [];
  for (let i = 0; i < (n & 3); i++) strings.push("s");
  return `${wholeOf(mixed)} ${wholeOf(strings)}`;
}
