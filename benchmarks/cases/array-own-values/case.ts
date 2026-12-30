// Copy the enumerable values of a numeric array.

const VALUES: number[] = [];
for (let index = 0; index < 256; index++) VALUES.push(index * 17);

export function work(seed: number): number {
  let total = seed;
  for (let round = 0; round < 64; round++) {
    VALUES[(round + seed) & 255] = round;
    for (const value of Object.values(VALUES)) total += value;
  }
  return total;
}

export const seed = 5;
