// `Math.clz32` over a mix of magnitudes, as a size class or a hash is taken.

const sizes = new Array<number>(1024);
for (let i = 0; i < sizes.length; i++) sizes[i] = Math.imul(i + 1, 0x9e3779b1) >>> (i & 31);

export function work(seed: number): number {
  let total = seed;
  for (let round = 0; round < 64; round++) {
    for (let i = 0; i < sizes.length; i++) total = (total + Math.clz32(sizes[i]! + round)) | 0;
  }
  return total;
}

export const seed = 5;
