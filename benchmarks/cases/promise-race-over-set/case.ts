export function work(seed: number): Promise<number> {
  return Promise.race(new Set([seed + 2, seed]));
}

export const seed = 7;
