// Generators, and the thing a `function*` is still refused for.
//
// Its own fixture rather than a corner of `tests/programs/unsupported`, because that
// one asserts every export in it is refused *by the lowering*. These are
// refused one step later: the generator is refused, and the function walking it
// then calls something that is not there -- which `drop_callers_of_refused`
// turns into NTS1003. Both are honest refusals and they are not the same shape,
// and a fixture that conflates them is one that stops meaning what it says.
//
// `tests/programs/async-unsupported` is the same split for the same reason.

// The **value** of a `yield`, which is what the caller passed to `next(v)`.
//
// A `for...of` calls `next()` with nothing, so the expression is always
// `undefined` there. Using it means the program expects a two-way
// conversation, and answering `undefined` to that is a wrong answer rather
// than a missing feature -- it runs, and produces numbers.
function* conversing(n: number): Generator<number, void, unknown> {
  const reply = yield n;
  yield reply === undefined ? n + 1 : n + 2;
}

export function yieldValue(n: number): number {
  let total = 0;
  for (const value of conversing(n)) {
    total = total + value;
  }
  return total;
}

// A `finally` that spans a `yield`, which is **iterator closing**: a `for...of`
// left by `break` or `return` calls `gen.return()` on the way out, which
// resumes the generator inside its `try` so the `finally` runs. It was a wrong
// answer that ran, then a refusal, and since #1857 it compiles and agrees.
let closedTimes = 0;

function* guarded(n: number): Generator<number, void, unknown> {
  try {
    yield n;
    yield n + 1;
  } finally {
    closedTimes = closedTimes + 1;
  }
}

export function abandonedWalk(n: number): number {
  closedTimes = 0;
  let total = 0;
  for (const value of guarded(n)) {
    total = total + value;
    break;
  }
  return total * 1000 + closedTimes;
}

// A `yield` with **no operand** was here until #1938: `yield;` hands over
// `undefined` now, and `tests/programs/a-yield-of-nothing` holds it.

// The `silent` generator that used to live here -- `function* silent():
// Generator<never> {}`, walked and reached by `next()` -- **moved to
// `tests/programs/generators` on 2026-09-20**, because it compiles. Its two arms are
// `walkOverNoElement` and `doneFromTheStart` there, beside a generator method
// with an empty body, which is the shape the test262 corpus writes 156 times.
//
// An example named `-unsupported` is a claim about what a compiler refuses, and
// it goes stale in the one direction nobody watches: the construct starts
// working and the file keeps saying it does not. `tooling/gate/example-refusals`
// is what caught this -- it counts each fixture's refusals and reported
// `generator-unsupported refuses 3, down from 5 -- edit the table`.
