// `new Int32Array(3.5)` has three elements over twelve bytes. The control gives
// a whole count. What a read past the end does is
// tests/outcomes/a-fractional-typed-array-count-is-not-a-bounds-proof.

export function constant(): string {
  const shorts = new Int16Array(3.5);
  return `${shorts.length} ${shorts.buffer.byteLength} ${shorts.join()}`;
}

export function computed(n: number): string {
  const count = Math.abs(n % 7) + 0.5;
  const ints = new Int32Array(count);
  let total = 0;
  for (let i = 0; i < ints.length; i++) {
    ints[i] = i + 1;
    total += ints[i];
  }
  return `${ints.length} ${ints.buffer.byteLength} ${total}`;
}

/** What `ToIndex` calls zero: no number, a fraction above -1, and `-0`. */
export function zero(n: number): string {
  const nothing = new Uint8Array(NaN);
  const under = new Uint8Array(-0.5);
  const negative = new Uint8Array(-0);
  const computed = new Uint8Array(Math.abs(n % 7) * 0 - 0.5);
  return `${nothing.length} ${under.length} ${1 / negative.length} ${computed.length}`;
}
