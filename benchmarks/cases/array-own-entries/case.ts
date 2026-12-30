// Read each enumerable array entry with its string index.

const VALUES: number[] = [];
for (let i = 0; i < 256; i++) VALUES.push((i * 37) & 1023);

export function work(seed: number): number {
  let total = 0;
  for (let round = 0; round < 64; round++) {
    VALUES[(round + seed) & 255] = round;
    for (const [key, value] of Object.entries(VALUES)) {
      total = (total + key.length + value) | 0;
    }
  }
  return total;
}

export const seed = 5;
