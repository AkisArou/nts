// **A pattern that names nothing still takes `GetIterator` or
// `RequireObjectCoercible`**, so `[,] = true`, `[] = 1`, `for ([] of [1])`
// and `({} = null)` throw a `TypeError`. Such a pattern reads no element, and
// nts lowered it as nothing at all: test262's `dstr/array-elision-val-*`,
// `array-empty-val-*` and `obj-empty-*`, 24 cases on C and 24 on LLVM,
// answered "nothing was thrown".
//
// Each case is thrown from a function the caller's `try` surrounds, so the
// throwing analysis has to count the guard, and from a `try` in the same
// function, which jumps to its handler.
//
// The control, `tests/programs/an-array-pattern-naming-nothing-over-an-array`,
// differs in one thing: every source is iterable, or an object.
//
// Found by #1849's census of the test262 records.

function elisionOverABoolean() {
  0, [,] = true;
}
function emptyOverANumber() {
  0, [] = 1;
}
function emptyOverNull() {
  0, [] = null;
}
function emptyObjectOverNull() {
  0, ({} = null);
}
function emptyObjectOverUndefined() {
  0, ({} = undefined);
}
function forOfOverNumbers() {
  for ([] of [1]) {
    return 0;
  }
  return 1;
}
function bindingOverABoolean() {
  const [,] = true;
}

/** @param {() => unknown} f @returns {number} */
function thrown(f) {
  try {
    f();
    return 0;
  } catch (e) {
    return e instanceof TypeError ? 1 : 2;
  }
}

/** @param {number} n @returns {number} */
export function patternsThatNameNothing(n) {
  let caught = 0;
  try {
    0, [, ,] = n;
  } catch (e) {
    caught = e instanceof TypeError ? 1 : 2;
  }
  return (
    caught +
    10 * thrown(elisionOverABoolean) +
    100 * thrown(emptyOverANumber) +
    1000 * thrown(emptyOverNull) +
    10000 * thrown(emptyObjectOverNull) +
    100000 * thrown(emptyObjectOverUndefined) +
    1000000 * thrown(forOfOverNumbers) +
    10000000 * thrown(bindingOverABoolean) +
    n
  );
}
