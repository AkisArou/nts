// **An operator that converts its operands throws a `TypeError` on a symbol.**
// `ToNumber` and `ToString` of a symbol throw (7.1.4, 7.1.17), so every
// relational, arithmetic, shift and bitwise operator, `+`, and unary `+`, `-`
// and `~` throw once their operands are evaluated. nts lowered the operator
// over the symbol's pointer: a comparison or an arithmetic operation whose two
// sides were different types, which the HIR verifier refused, or no throw at
// all where the result went unused, as in test262's
// `expressions/{less-than,greater-than}/bigint-and-symbol`, two cases on C and
// two on LLVM. TypeScript refuses these operators on a symbol (TS2365, TS2469);
// unchecked JavaScript may write them.
//
// The control, `tests/programs/a-number-operand-of-a-converting-operator`,
// differs in one thing: the operand is the number 7, which every operator
// here accepts.
//
// Found by #1849's census of the test262 records.

const operand = Symbol("seven");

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
