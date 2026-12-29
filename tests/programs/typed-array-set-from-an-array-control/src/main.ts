// The stores of `typed-array-set-from-an-array`, one at a time.

export function wraps(seed: number): string {
  const bytes = new Uint8Array(5);
  const first = [seed, seed + 255, -1];
  for (let i = 0; i < first.length; i++) bytes[i] = first[i];
  const second = [seed + 0.75, NaN];
  for (let i = 0; i < second.length; i++) bytes[3 + i] = second[i];
  return bytes.join();
}

export function kinds(seed: number): string {
  const source = [seed + 0.5, -seed, 300, NaN, -0];
  const bytes = new Int8Array(6);
  const floats = new Float32Array(6);
  const shorts = new Int16Array(5);
  for (let i = 0; i < source.length; i++) {
    bytes[1 + i] = source[i];
    floats[1 + i] = source[i];
    shorts[i] = source[i];
  }
  return `${bytes.join()} ${floats.join()} ${shorts.join()} ${Object.is(floats[5], -0)}`;
}
