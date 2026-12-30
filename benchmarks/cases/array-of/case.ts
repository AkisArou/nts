// Build arrays of successive coordinates and read their values.

export function work(seed: number): number {
  let total = 0;
  for (let index = 0; index < 2048; index++) {
    const point = Array.of(seed + index, seed - index);
    total += point[0]! + point[1]!;
  }
  return total;
}

export const seed = 7;
