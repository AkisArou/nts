/** @param {string | undefined} input */
export function control(input) {
  return /^undefined$/.test(String(input));
}

/** @param {string | undefined} input */
export function subject(input) {
  return /^undefined$/.test(input);
}
