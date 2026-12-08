// Consume the full outputs so each lane formats the same decimal strings.
export function format(seed: number): number {
  let total = 0;
  for (let round = 0; round < 64; round++) {
    const base = round + seed;
    const value = base / 7;
    const precision = value.toPrecision(12);
    const exponential = (value * 1e-8).toExponential(8);
    const shortest = (value / 1024).toExponential();
    const fixed = (base * 0.125).toFixed(2);
    for (let i = 0; i < precision.length; i++) {
      total = (total + precision.charCodeAt(i)) | 0;
    }
    for (let i = 0; i < exponential.length; i++) {
      total = (total + exponential.charCodeAt(i)) | 0;
    }
    for (let i = 0; i < shortest.length; i++) {
      total = (total + shortest.charCodeAt(i)) | 0;
    }
    for (let i = 0; i < fixed.length; i++) {
      total = (total + fixed.charCodeAt(i)) | 0;
    }
  }
  return total;
}

export const seed = 3;
