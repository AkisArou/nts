// run: check
//
// A module `var` read before its declaration runs holds `undefined`, and a
// read whose type cannot carry it stops by name rather than answer a value:
// `readLate()` is typed `number`, so the call before `var late = 3` stops,
// where node prints `undefined` through a type TypeScript cannot see is wrong.
// tests/programs/a-module-var-read-before-its-declaration is the reader that
// admits `undefined` and agrees with node.

function readLate(): number {
  return late;
}

console.log(readLate());
var late = 3;
console.log(readLate());

export function after(n: number): number {
  return late + n;
}
