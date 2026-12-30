// Unchecked JavaScript. Both sides of ** undergo numeric conversion before
// power lowering can use them, including when a literal lets it fold the power.
const seven = "7";
const two = "2";

/** @param {number} n @returns {number} */
export function f(n) {
  return seven ** 2 + n;
}

/** @param {number} n @returns {number} */
export function stringOnRight(n) {
  return (n & 3) ** two;
}
