// Enumerate the present indices of an array with gaps.

const VALUES = new Array<number | undefined>(513);
for (let index = 0; index < 512; index += 2) VALUES[index] = index;
VALUES[512] = undefined;

export function work(seed: number): number {
  let total = seed;
  for (let round = 0; round < 64; round++) {
    for (const key of Object.keys(VALUES)) total += key.length;
  }
  return total;
}

export const seed = 5;
