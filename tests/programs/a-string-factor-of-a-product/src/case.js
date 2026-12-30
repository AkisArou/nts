// Control for a-string-base-of-a-power. Multiplication already converts a
// string operand to a number on either side.
const seven = "7";
const two = "2";

/** @param {number} n @returns {number} */
export function f(n) {
  return seven * seven + n;
}

/** @param {number} n @returns {number} */
export function stringOnRight(n) {
  return (n & 3) * two;
}
