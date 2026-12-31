/** @param {string | { hour: number }} value */
function describe(value) {
  return typeof value === "string" ? "text " + value.length : "record";
}

let moduleArg = "abc";
const moduleBefore = describe(moduleArg);
moduleArg = { hour: 23 };
let moduleArgControl = "abc";
const moduleBeforeControl = describe(moduleArgControl);
moduleArgControl = "after";

/** @returns {string} */
export function moduleBinding() { return moduleBefore + "/" + describe(moduleArg); }
/** @returns {string} */
export function moduleControl() { return moduleBeforeControl + "/" + describe(moduleArgControl); }

/** @returns {string} */
export function local() {
  let value = "abc";
  const before = typeof value;
  value = { hour: 23 };
  return before + "/" + typeof value;
}
/** @returns {string} */
export function localControl() {
  let value = "abc";
  const before = typeof value;
  value = "after";
  return before + "/" + typeof value;
}

/** @returns {string} */
export function parameter(value = "abc") {
  const before = typeof value;
  value = { hour: 23 };
  return before + "/" + typeof value;
}
/** @returns {string} */
export function parameterControl(value = "abc") {
  const before = typeof value;
  value = "after";
  return before + "/" + typeof value;
}

/** @returns {string} */
export function iteration() {
  let answer = "";
  for (let value of ["abc", "again"]) {
    answer += typeof value + "/";
    value = { hour: 23 };
    answer += typeof value + "/";
  }
  return answer;
}
/** @returns {string} */
export function iterationControl() {
  let answer = "";
  for (let value of ["abc", "again"]) {
    answer += typeof value + "/";
    value = "after";
    answer += typeof value + "/";
  }
  return answer;
}

/** @returns {string} */
export function captured() {
  let value = "abc";
  const read = () => typeof value;
  const write = () => { value = { hour: 23 }; };
  const before = read();
  write();
  return before + "/" + read();
}
/** @returns {string} */
export function capturedControl() {
  let value = "abc";
  const read = () => typeof value;
  const write = () => { value = "after"; };
  const before = read();
  write();
  return before + "/" + read();
}

/** @param {boolean} change @returns {number} */
export function guarded(change) {
  let value = "abc";
  if (change) value = { length: 23 };
  if (typeof value === "string") return value.length + 1;
  return value.length;
}
/** @param {boolean} change @returns {number} */
export function guardedControl(change) {
  let value = "abc";
  if (change) value = "after";
  if (typeof value === "string") return value.length + 1;
  return value.length;
}

/** @returns {string} */
export function forwarded() {
  let first = "a";
  let second = "b";
  let third = "c";
  for (const character of "abc") {
    first = second;
    second = third;
    third = null;
  }
  return typeof first;
}
/** @returns {string} */
export function forwardedControl() {
  let first = "a";
  let second = "b";
  let third = "c";
  for (const character of "abc") {
    first = second;
    second = third;
    third = "after";
  }
  return typeof first;
}
