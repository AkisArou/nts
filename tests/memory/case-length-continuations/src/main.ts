function makeSlice(n: number): string {
  const owner = (n < 0 ? "[ABCDEFGHIJKLMNOPQRSTUVWXYZ" : "[abcdefghijklmnopqrstuvwxyz") + String(n);
  return owner.slice(1, owner.length - 1);
}

// Only the converted text's length is read. A negative n changes the text,
// and a positive n leaves it as it was.
function lowerLength(n: number): number {
  const input = makeSlice(n);
  return input.toLowerCase().length;
}

export function work(n: number): number {
  return lowerLength(n) + lowerLength(-n);
}
