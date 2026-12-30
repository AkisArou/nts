export async function work(seed: number): Promise<number> {
  const values = await Promise.all(new Set([seed, seed + 1, seed + 2]));
  return values[0] + values[1] + values[2];
}

export const seed = 7;
