// The control for `tests/programs/a-symbol-operand-of-a-converting-operator`,
// which says why it exists: the same operators over the number 7, which
// each of them accepts, so none throws.

const operand = 7;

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
export function operands(n) {
  return (
    thrown(() => 3n < operand) +
    10 * thrown(() => operand > 3n) +
    100 * thrown(() => n <= operand) +
    1000 * thrown(() => operand - n) +
    10000 * thrown(() => n * operand) +
    100000 * thrown(() => operand + "") +
    1000000 * thrown(() => operand | 0) +
    10000000 * thrown(() => +operand) +
    100000000 * thrown(() => -operand) +
    1000000000 * thrown(() => ~operand) +
    10000000000 * thrown(() => operand ** 2) +
    n
  );
}
