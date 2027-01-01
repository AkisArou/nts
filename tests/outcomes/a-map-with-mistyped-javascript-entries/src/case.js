// Each second entry tests a key and value outside the types inferred from
// the first entry. The controls have the same shape with matching kinds.

/** @param {number} key */
export function mixedStringAndNumber(key) {
  return new Map([["foo", "bar"], [key, key]]).size;
}

/** @param {number} key */
export function strings(key) {
  return new Map([["foo", "bar"], [String(key), String(key)]]).size;
}

/** @param {number} key */
export function mixedNumberAndBigInt(key) {
  const map = new Map([[key, key], [1n, 1n]]);
  return map.has(1n);
}

/** @param {number} key */
export function numbers(key) {
  const map = new Map([[key, key], [1, 1]]);
  return map.has(1);
}

/** @param {number} key */
export function mixedConditionalValue(key) {
  const map = new Map([["foo", "str"]]);
  map.set("foo", key < 0 ? 1 : "str");
  return String(map.get("foo").length);
}

/** @param {number} key */
export function conditionalStrings(key) {
  const map = new Map([["foo", "str"]]);
  map.set("foo", key < 0 ? "1" : "str");
  return String(map.get("foo").length);
}
