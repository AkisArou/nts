// expect: an extracted call of builtin `Array.prototype.at`, which requires an array receiver
//
// `Array.prototype.at` read as a value and called on an object that only looks
// like an array. The intrinsic reads array storage, so a receiver that has
// none is refused by name. The control is the same call on an array.

export function arrayLike(): unknown {
  const at = Array.prototype.at;
  return at.call({ 0: 7, length: 1 }, 0);
}

export function arrayControl(): unknown {
  const at = Array.prototype.at;
  return at.call([7], 0);
}
