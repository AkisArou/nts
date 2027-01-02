// The checker types `v ?? "none"` as the string alone where `v` is declared
// only `undefined`, and a function returning `v` as returning nothing. A value
// stored there has neither type: the program answers as node does or stops by
// name. Each control differs in what is stored, or in the default's kind.

class Defaulted {
  answer = "";
  get x() { return; }
  set x(v) { this.answer = v ?? "none"; }
}

/** @param {number} n */
export function numberOrAString(n) {
  const defaulted = new Defaulted();
  defaulted.x = n;
  return String(defaulted.answer);
}

/** @param {number} n */
export function stringOrAString(n) {
  const defaulted = new Defaulted();
  defaulted.x = String(n);
  return defaulted.answer;
}

/** @param {number} n */
export function returnedAfterAWrite(n) {
  let answer = false;
  (function (absent) {
    const read = () => absent;
    absent = n;
    answer = read() === undefined;
  })();
  return answer;
}

/** @param {number} n */
export function returnedAfterWritingUndefined(n) {
  let answer = n < 0;
  (function (absent) {
    const read = () => absent;
    absent = undefined;
    answer = read() === undefined;
  })();
  return answer;
}

/** @param {number} n */
export function widenedOrANumber(n) {
  let held = 1;
  if (n > 0) held = "text";
  return String(held || 5);
}

/** @param {number} n */
export function numberOrANumber(n) {
  let held = 1;
  if (n > 0) held = 2;
  return String(held || 5);
}

class Taken {
  answer = "";
  get x() { return; }
  set x(v) {
    const { p = "none" } = { p: v };
    this.answer = p;
  }
}

/** @param {number} n */
export function numberPastADefault(n) {
  const taken = new Taken();
  taken.x = n;
  return String(taken.answer);
}

/** @param {number} n */
export function stringPastADefault(n) {
  const taken = new Taken();
  taken.x = String(n);
  return taken.answer;
}
