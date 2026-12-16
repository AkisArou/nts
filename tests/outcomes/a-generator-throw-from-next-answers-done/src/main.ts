// A generator whose body throws must leave `next()` by that throw, which the
// caller's `try` catches.
//
// On c, llvm and jvm (main 6931942d), `next()` answers `{ done: true }`
// instead, and the raise is left pending: the next call that tests for a raise
// throws it there, far from its `try`. Found by #1478, whose escape fixtures
// could not test a refusal at a `yield` because of it.
//
// **Control:** `stepByForOf`, the same generator stepped by `for...of` where
// it is made instead of by `next()`, which agrees.
//
// **Expected, confirmed under node:** `RangeError` where the body throws, `ok`
// where it does not, and `ok` again after.
function boom(n: number): string {
  if (n > 0) throw new RangeError("boom");
  return "ok";
}

function* pieces(n: number): Generator<string> {
  yield boom(n);
}

function stepByForOf(n: number): string {
  try {
    for (const piece of pieces(n)) {
      return piece;
    }
    return "done";
  } catch (error) {
    return error instanceof RangeError ? "RangeError" : "another error";
  }
}

function stepByNext(n: number): string {
  try {
    const first = pieces(n).next();
    if (first.done) {
      return "done";
    }
    return first.value;
  } catch (error) {
    return error instanceof RangeError ? "RangeError" : "another error";
  }
}

observe("for...of (control), no throw", stepByForOf(0));
observe("for...of (control), throws", stepByForOf(1));
observe("for...of (control), after", stepByForOf(0));
observe("next(), no throw", stepByNext(0));
observe("next(), throws", stepByNext(1));
observe("next(), after", stepByNext(0));
done();
