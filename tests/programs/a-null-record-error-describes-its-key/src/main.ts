// Both arms enter the explicit TypeError path. An object key with its
// own toString is left undescribed, while a long symbol is abbreviated.
function read(record: Record<string, unknown> | null, key: any): string {
  try {
    return String(record![key]);
  } catch (error) {
    return error instanceof TypeError ? error.message : "unexpected exception";
  }
}

export function objectKey(n: number): string {
  const key = { toString() { return "key " + String(n); } };
  return read(null, key);
}

export function symbolKey(n: number): string {
  const key = Symbol("left".repeat(20) + String(n) + "right".repeat(20));
  return read(null, key);
}
