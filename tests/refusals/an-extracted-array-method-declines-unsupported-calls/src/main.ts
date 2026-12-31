// expect: an extracted call of builtin `Array.prototype.every`, which has no extracted call implementation
//
// `Array.prototype.every` read as a value and called: the callback walk is
// compiled only at a direct call, so the extracted one is refused by name. The
// control is the direct call. An extracted method that is implemented, on a
// receiver that is no array, is
// tests/refusals/an-extracted-array-method-declines-an-array-like.

export function unsupportedEntry(): boolean {
  const every = Array.prototype.every;
  return every.call([7], (value: number) => value > 0);
}

export function directControl(): boolean {
  return [7].every(value => value > 0);
}
