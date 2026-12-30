// expect: an extracted call of builtin `Array.prototype.at`, which requires an array receiver
// expect: an extracted call of builtin `Array.prototype.every`, which has no extracted call implementation

export function arrayLike(): unknown {
  const at = Array.prototype.at;
  return at.call({ 0: 7, length: 1 }, 0);
}

export function arrayControl(): unknown {
  const at = Array.prototype.at;
  return at.call([7], 0);
}

export function unsupportedEntry(): boolean {
  const every = Array.prototype.every;
  return every.call([7], (value: number) => value > 0);
}

export function directControl(): boolean {
  return [7].every(value => value > 0);
}
