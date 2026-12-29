// expect: a copy of a collection this function also puts values of another type in
//
// `wide` puts a string in a `Set<number>`, so a copy of it is one more set
// whose members are not of its type: a read of one stops the program, where
// node gives the string. Refused at the copy, in the program, until a set's
// members are held as what the program writes to it. `tests/typescript/`
// `map-set-contents/methods-*-set.ts` hold the same for `Set`'s operations.
export function copied(n: number): number {
  const numbers = new Map<string, number>([["n", n]]);
  const wide: Map<string, number | string> = numbers;
  wide.set("text", "x" + String(n));
  let size = 0;
  for (const [key, value] of new Map(numbers)) {
    size += key.length + String(value).length;
  }
  return size;
}
