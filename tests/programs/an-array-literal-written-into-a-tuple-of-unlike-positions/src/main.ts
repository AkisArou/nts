// **An array literal is built as the array it is written for, inside a tuple
// too.** A tuple of unlike positions holds each of them erased, so the slot says
// nothing of `[1, 2, 3]` written for its `(number | string)[]`: the literal was
// built as the `number[]` it is by itself, and everything that then read the
// position at its declared type read flat numbers as tagged values. C and LLVM
// answered from the words beside them, and the JVM threw a `ClassCastException`.
//
//   position   one array, and an array of them with an empty row
//   cast       `[1, 2] as Item[]`, which says it as a declaration does
//   returned   a tuple returned where its type is declared
//   controls   a `number[]` position, and the same literal in a `const` of its own
type Item = number | string | undefined;

class Holder {
  n = 1;
}

function twos(held: any): number {
  const items = held as unknown[];
  let found = 0;
  for (let i = 0; i < items.length; i++) if (items[i] === 2) found += 1;
  return found;
}

export function position(n: number): string {
  const row: [Holder, readonly Item[]] = [new Holder(), [n, 2, 3]];
  const items = row[1];
  return `${twos(row[1])} ${items.length} ${String(items[0])} ${typeof items[1]}`;
}

export function rows(n: number): string {
  const row: [Holder, Item[][]] = [new Holder(), [[n, 2], [], ["a", 2, undefined]]];
  let text = "";
  for (const items of row[1]) text += `${items.length}:${twos(items)} `;
  row[1][1].push("late", 2);
  return `${text}${twos(row[1][1])} ${String(row[1][1][0])}`;
}

export function cast(n: number): string {
  const items = [n, 2] as Item[];
  items.push("late");
  return `${twos(items)} ${String(items[2])}`;
}

function pair(n: number): [Holder, Item[]] {
  return [new Holder(), [n, 2]];
}

export function returned(n: number): string {
  const [holder, items] = pair(n);
  return `${holder.n} ${twos(items)} ${String(items[0])}`;
}

export function numbersControl(n: number): number {
  const row: [Holder, number[]] = [new Holder(), [n, 2, 3]];
  const items = row[1];
  let sum = 0;
  for (let i = 0; i < items.length; i++) sum += items[i];
  return sum;
}

export function constControl(n: number): string {
  const items: readonly Item[] = [n, 2, 3];
  return `${twos(items)} ${items.length}`;
}
