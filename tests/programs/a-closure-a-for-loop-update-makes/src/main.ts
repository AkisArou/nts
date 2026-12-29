// A closure made in a `for (let ...)` loop's update or test holds the binding
// that same expression then writes.
//
// The language copies a `for` head's `let` into a new binding before each
// test and update, so a closure made in the update captures the next
// iteration's binding, and the update's own `++i` then increments it:
// `for (let i = 0; i < 5; a.push(() => i), ++i)` gives `a[k]() === k + 1`.
// The compiler copied the value where the closure was made, which is exact
// for a closure made in the body and answered `k` here. Found by test262's
// language/statements/let/syntax/let-closure-inside-next-expression.js.
//
// Where the update or the test both makes such a closure and writes the
// name, the binding lives in a cell, and each iteration gets a fresh one.
//
// **The controls** are the same loop with its closure made in the body,
// which stays a copy, a closure the initializer makes, which keeps the first
// binding, and an update that captures a name it does not write.

function updates(n: number): string {
  const made: (() => number)[] = [];
  for (let i = 0; i < n; made.push(() => i), ++i) {}
  return made.map((f) => f()).join(" ");
}

function tests(n: number): string {
  const made: (() => number)[] = [];
  for (let i = 0; (made.push(() => i), i++ < n); ) {}
  return made.map((f) => f()).join(" ");
}

function bodies(n: number): string {
  const made: (() => number)[] = [];
  for (let i = 0; i < n; i++) {
    made.push(() => i);
  }
  return made.map((f) => f()).join(" ");
}

function initializers(n: number): string {
  const first: (() => number)[] = [];
  const made: (() => number)[] = [];
  for (let i = 0, f = (): number => i; i < n; made.push(() => i), i++) {
    first.push(f);
  }
  return `${first.map((f) => f()).join(" ")}/${made.map((f) => f()).join(" ")}`;
}

function capturesOnly(n: number): string {
  const made: (() => number)[] = [];
  for (let i = n, k = 0; k < n; made.push(() => i), k++) {}
  return made.map((f) => f()).join(" ");
}

const atLoad = updates(5);

export function observed(n: number): string {
  const count = n & 3;
  return [atLoad, updates(count), tests(count), bodies(count), initializers(count), capturesOnly(count)].join(",");
}
