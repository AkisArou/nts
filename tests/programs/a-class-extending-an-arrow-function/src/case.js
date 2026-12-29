// **A class whose heritage is an arrow function throws as it is defined.**
// `ClassDefinitionEvaluation` throws a `TypeError` when the `extends` operand
// is not a constructor, and an arrow function, async or not, never is. nts
// defined the class and went on: test262's
// `expressions/class/heritage-{,async-}arrow-function`, two cases on C and two
// on LLVM. TypeScript refuses such a heritage (TS2507); unchecked JavaScript
// may write it.
//
// The control, `tests/programs/a-class-extending-a-class-expression`, differs
// in one thing: the heritage is a class expression, which is a constructor.
//
// Found by #1849's census of the test262 records.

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
      var C = class extends (() => {}) {};
    }) +
    " | " +
    thrown(() => {
      class D extends (async () => { /* 😀 the arrow includes its original whitespace and comments, and this one has enough source text to reach the diagnostic limit. */ }) {}
    }) +
    " | " + n
  );
}
