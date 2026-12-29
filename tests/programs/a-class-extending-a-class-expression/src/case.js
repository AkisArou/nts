// The control for `tests/programs/a-class-extending-an-arrow-function`, which
// says why it exists: the heritage is a class expression, a constructor, so
// defining the class throws nothing.

/** @param {() => unknown} f @returns {string} */
function thrown(f) {
  try {
    f();
    return "defined";
  } catch (e) {
    return (e instanceof TypeError ? "type error " : "other error ") + String(e);
  }
}

/** @param {number} n @returns {string} */
export function definitions(n) {
  return (
    thrown(() => {
      var C = class extends (class {}) {};
    }) +
    " | " +
    thrown(() => {
      class D extends (class {}) {}
    }) +
    " | " + n
  );
}
