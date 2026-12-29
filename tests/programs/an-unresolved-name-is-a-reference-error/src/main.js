// A read of a name that no scope declares throws a `ReferenceError`, and
// `typeof` of one answers "undefined" without throwing. Each case has a
// control that differs in one thing, the name being declared, and agrees
// with node on every backend.

/** @param {unknown} e @returns {string} */
function described(e) {
  return e instanceof ReferenceError ? "ReferenceError: " + e.message : "not a ReferenceError";
}

/** @param {number} n @returns {string} */
export function readThrows(n) {
  try {
    return String(undeclaredName) + n;
  } catch (e) {
    return described(e) + n;
  }
}

/** @param {number} n @returns {string} */
export function readThrowsControl(n) {
  const declaredName = "declared";
  try {
    return String(declaredName) + n;
  } catch (e) {
    return described(e) + n;
  }
}

/** @param {number} n @returns {string} */
export function typeofAnswers(n) {
  return typeof undeclaredName + n;
}

/** @param {number} n @returns {string} */
export function typeofAnswersControl(n) {
  let declaredName;
  return typeof declaredName + n;
}

/** @param {number} n @returns {string} */
export function effectsBeforeTheReadRun(n) {
  let log = "";
  try {
    log += "a";
    log += String(undeclaredName);
    log += "b";
  } catch (e) {
    log += described(e);
  }
  return log + n;
}

/** @param {number} n @returns {string} */
export function effectsBeforeTheReadRunControl(n) {
  const declaredName = "c";
  let log = "";
  try {
    log += "a";
    log += String(declaredName);
    log += "b";
  } catch (e) {
    log += described(e);
  }
  return log + n;
}

/** @param {number} n @returns {string} */
export function aDefaultThatIsUsedThrows(n) {
  try {
    const [value = undeclaredName] = [];
    return String(value) + n;
  } catch (e) {
    return described(e) + n;
  }
}

/** @param {number} n @returns {string} */
export function aDefaultThatIsUsedThrowsControl(n) {
  const declaredName = "default";
  try {
    const [value = declaredName] = [];
    return String(value) + n;
  } catch (e) {
    return described(e) + n;
  }
}

/** @param {number} n @returns {string} */
export function aDefaultThatIsSkippedDoesNotThrow(n) {
  try {
    const [value = undeclaredName] = ["given"];
    return String(value) + n;
  } catch (e) {
    return described(e) + n;
  }
}
