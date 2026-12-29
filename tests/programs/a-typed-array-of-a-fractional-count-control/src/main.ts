// `a-typed-array-of-a-fractional-count` with a whole count.

export function constant(): string {
  const shorts = new Int16Array(3);
  return `${shorts.length} ${shorts.buffer.byteLength} ${shorts.join()}`;
}

export function computed(n: number): string {
  const count = Math.abs(Math.trunc(n) % 7) || 0;
  const ints = new Int32Array(count);
  let total = 0;
  for (let i = 0; i < ints.length; i++) {
    ints[i] = i + 1;
    total += ints[i];
  }
  return `${ints.length} ${ints.buffer.byteLength} ${total}`;
}
