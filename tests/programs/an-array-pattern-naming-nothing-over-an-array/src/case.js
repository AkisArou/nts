// The control for `tests/programs/an-array-pattern-naming-nothing-over-a-non-iterable`:
// the same patterns, each over an iterable or an object, so none throws. It
// agrees with node before and after the guard that the fixture needs.

function elisionOverAnArray() {
  0, [,] = [true];
}
function emptyOverAnArray() {
  0, [] = [1];
}
function emptyOverAString() {
  0, [] = "s";
}
function emptyObjectOverAnObject() {
  0, ({} = { a: 1 });
}
function emptyObjectOverANumber() {
  0, ({} = 1);
}
function forOfOverArrays() {
  for ([] of [[1]]) {
    return 0;
  }
  return 1;
}
function bindingOverAnArray() {
  const [,] = [true];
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
    0, [, ,] = [n];
  } catch (e) {
    caught = e instanceof TypeError ? 1 : 2;
  }
  return (
    caught +
    10 * thrown(elisionOverAnArray) +
    100 * thrown(emptyOverAnArray) +
    1000 * thrown(emptyOverAString) +
    10000 * thrown(emptyObjectOverAnObject) +
    100000 * thrown(emptyObjectOverANumber) +
    1000000 * thrown(forOfOverArrays) +
    10000000 * thrown(bindingOverAnArray) +
    n
  );
}
