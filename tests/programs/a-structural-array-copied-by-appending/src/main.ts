// Copying an array of structural objects by writing each element at the copy's
// length grows the copy, as node does. This compiler aborted with
//
//     nts: refused: index 0 is outside [0, 0)
//
// on C, LLVM and the JVM, and under reference counting on C and LLVM, until
// #1122 let a checked write grow an array of managed elements (#1164).
// `a-reference-array-write-at-the-next-slot` covers one write past a class
// array's end. This file covers the shape found by #1163: a structural element
// type, and an empty array grown in a loop over a readonly parameter.
type Token = { id: number };

// Literals, not push: a push anywhere in this program makes every array
// growable on the JVM, and this file would stop testing the JVM route.
function tokens(n: number): Token[] {
  if (n === 0) return [];
  if (n === 1) return [{ id: 1 }];
  return [{ id: 1 }, { id: 2 }, { id: 3 }];
}

// The length, then each stored id and whether the slot holds the source's own
// object (`=`) or another one (`!`).
function describe(copied: readonly Token[], input: readonly Token[]): string {
  let text = "" + copied.length;
  for (let i = 0; i < copied.length; i++) {
    text += ":" + copied[i].id + (copied[i] === input[i] ? "=" : "!");
  }
  return text;
}

// #1163's copy: each element is written at the copy's length.
function copy(input: readonly Token[]): Token[] {
  const before: Token[] = [];
  for (const value of input) before[before.length] = value;
  return before;
}

// **Control.** The same copy into slots that already exist. They hold other
// objects with the same ids until they are overwritten.
function overwrite(input: readonly Token[]): Token[] {
  const before: Token[] = tokens(input.length);
  let at = 0;
  for (const value of input) before[at++] = value;
  return before;
}

export function appendAtLength(n: number): string {
  const input = tokens(n);
  return describe(copy(input), input);
}

export function writeInBounds(n: number): string {
  const input = tokens(n);
  return describe(overwrite(input), input);
}
