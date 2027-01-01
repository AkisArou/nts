// The corresponding direct calls need no realm callable.
export function codeUnit(index: number) {
  return "123".charCodeAt(index);
}

export function codePoint(index: number) {
  return "A😀B".codePointAt(index) ?? -1;
}

export function relativeAt(index: number) {
  const value = "A😀B".at(index);
  return value === undefined ? "missing" : value.charCodeAt(0).toString();
}

export function searchDefaults() {
  return [
    "undefined!".indexOf("undefined"),
    "anull".indexOf("null", undefined),
    "ababa".lastIndexOf("a"),
    "ababa".lastIndexOf("a", undefined),
    "ababa".lastIndexOf("a", 0),
    "ababa".lastIndexOf("a", NaN),
  ].join(",");
}

export function repeatCount(raises: boolean) {
  try {
    return "12".repeat(raises ? -1 : 2);
  } catch (error) {
    return error instanceof RangeError ? "RangeError" : "other";
  }
}
