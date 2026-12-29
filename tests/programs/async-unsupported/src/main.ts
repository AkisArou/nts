// The parts of `async` this lowering still refuses, each by name.
//
// `async` itself lowers now, for the shape that needs no suspension -- see
// `tests/programs/async`, which asserts answers. This file is the other half: the
// constructs that are *not* implemented, kept separate because in
// `tests/programs/unsupported` one refusal among many satisfies the test, and a case
// that produces *no* diagnostic hides behind the cases that do.
//
// That was not hypothetical here. `twice` used to lower silently and wrongly:
// `Promise<number>` became `void`, the multiply happened, and the result was
// converted to nothing --
//
//   export func twice(n: f64) -> void {
//     %2 = mul %0, %3 : f64
//     %4 = convert %2 : void    <- the return value, discarded
//     ret %4
//   }
//
// -- which the SSA verifier accepted. A caller got `undefined` where it asked
// for a number, with nothing said at compile time. It lowers correctly now and
// lives in `tests/programs/async`.

// This one lowers, and is the working neighbour of the shape below.
async function inner(n: number): Promise<number> {
  return n + 1;
}

export async function outer(n: number): Promise<number> {
  return await inner(n);
}

// Two suspension mechanisms at once: the frame has to survive being resumed
// from a consumer and from an awaited promise both.
//
// **This one lowers as of 2026-09-12** and is kept here as the neighbour of the
// case below, which does not. `tests/programs/an-async-generator` is where it is
// measured.
export async function* streamed(n: number): AsyncGenerator<number> {
  yield n;
}

// A loop whose *iteration protocol* suspends, so the suspension points are
// inside machinery the source never wrote.
//
// Still refused, and the message moved to say so more precisely: the loop form
// is fine now, and what has no representation is `AsyncIterable<T>` itself --
// a `[Symbol.asyncIterator]()` handing back an object with a `next()` returning
// `Promise<IteratorResult<T>>`. An `AsyncGenerator<T, …>` in the same position
// walks.
export async function consumed(xs: AsyncIterable<number>): Promise<number> {
  let total = 0;
  for await (const x of xs) {
    total = total + x;
  }
  return total;
}

// The others this file held lower and are measured where they answer: a
// `finally` that spans an `await` in `tests/programs/async-finally`, a promise
// settled with a promise in `tests/programs/a-promise-settled-with-a-promise`,
// and `Promise.all` of values and of a tuple in
// `tests/programs/promise-all-of-a-tuple`.
