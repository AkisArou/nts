// An object pattern over an object literal reads a key the literal lacks as
// `undefined`, so its default applies. Each control differs in one thing, the
// literal having the key, and agrees with node on every backend.

/** @param {number} n @returns {number} */
export function aDefaultForAnAbsentKey(n) {
  const { x: y = 33 } = {};
  return y + n;
}

/** @param {number} n @returns {number} */
export function aDefaultForAnAbsentKeyControl(n) {
  const { x: y = 33 } = { x: 1 };
  return y + n;
}

/** @param {number} n @returns {string} */
export function noDefault(n) {
  const { x } = {};
  return String(x) + n;
}

/** @param {number} n @returns {string} */
export function noDefaultControl(n) {
  const { x } = { x: "present" };
  return String(x) + n;
}

/** @param {number} n @returns {number} */
export function aNestedPatternTakesItsDefault(n) {
  const { w: { a } = { a: n } } = {};
  return a;
}

/** @param {number} n @returns {number} */
export function aNestedPatternTakesItsDefaultControl(n) {
  const { w: { a } = { a: n } } = { w: { a: 2 } };
  return a;
}

/** @param {number} n @returns {number} */
export function theDefaultRunsOnce(n) {
  let calls = 0;
  const { x = ++calls } = {};
  return calls * 10 + x + n;
}

/** @param {number} n @returns {number} */
export function theDefaultRunsOnceControl(n) {
  let calls = 0;
  const { x = ++calls } = { x: 5 };
  return calls * 10 + x + n;
}
