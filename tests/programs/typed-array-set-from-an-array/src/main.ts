// `set` from a plain array stores each number as `view[i] = v` does, wrapping
// or rounding it to the element; from an offset, and with a
// `RangeError` before anything is written where the array does not fit. The
// control copies the same numbers one store at a time.

export function wraps(seed: number): string {
  const bytes = new Uint8Array(5);
  bytes.set([seed, seed + 255, -1]);
  bytes.set([seed + 0.75, NaN], 3);
  return bytes.join();
}

export function kinds(seed: number): string {
  const source = [seed + 0.5, -seed, 300, NaN, -0];
  const bytes = new Int8Array(6);
  bytes.set(source, 1);
  const floats = new Float32Array(6);
  floats.set(source, 1.9);
  const shorts = new Int16Array(5);
  shorts.set(source, NaN);
  return `${bytes.join()} ${floats.join()} ${shorts.join()} ${Object.is(floats[5], -0)}`;
}

export function overAWindow(seed: number): string {
  const whole = new Uint8Array(6);
  whole.subarray(2, 5).set([seed, seed + 1, seed + 2]);
  return whole.join();
}

export function outside(seed: number): string {
  const bytes = new Uint8Array(3);
  let out = "";
  for (const at of [2, -1, 4, Infinity]) {
    try {
      bytes.set([seed, 7], at);
      out += "stored;";
    } catch (error) {
      out += error instanceof RangeError ? "RangeError;" : "other;";
    }
  }
  bytes.set([], 3);
  const source = new Int16Array([seed, 300]);
  for (const at of [1, 2, -1]) {
    try {
      bytes.set(source, at);
      out += "stored;";
    } catch (error) {
      out += error instanceof RangeError ? "RangeError;" : "other;";
    }
  }
  return `${out}${bytes.join()}`;
}
