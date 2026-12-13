function makeSlice(n: number): string {
  const owner = (n < 0 ? "[ABCDEFGHIJKLMNOPQRSTUVWXYZ" : "[abcdefghijklmnopqrstuvwxyz") + String(n);
  return owner.slice(1, owner.length - 1);
}

function ownedInput(n: number): number {
  const input = makeSlice(n);
  const converted = input.toLowerCase();
  return converted.length + converted.charCodeAt(0);
}

function borrowedInput(n: number): number {
  const input = makeSlice(n);
  const converted = input.toUpperCase();
  const read = converted.length + converted.charCodeAt(0);
  return read + input.charCodeAt(input.length - 1);
}

export function work(n: number): number {
  return ownedInput(n) + ownedInput(-n) + borrowedInput(n) + borrowedInput(-n);
}
