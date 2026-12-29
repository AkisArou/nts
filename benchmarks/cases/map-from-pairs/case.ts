// A small `Map` written as its pairs, made for each call and read a few times:
// a table of handlers or options a function builds where it needs it. The copy
// is `new Map(map)`.

function options(seed: number): Map<string, number> {
  return new Map([
    ["width", seed],
    ["height", seed * 2],
    ["depth", 3],
    ["margin", seed + 1],
  ]);
}

export function work(seed: number): number {
  let total = 0;
  for (let round = 0; round < 1024; round++) {
    const made = options((round + seed) | 0);
    const copy = new Map(made);
    total = (total + (made.get("height") ?? 0) + (copy.get("margin") ?? 0) + copy.size) | 0;
  }
  return total;
}

export const seed = 5;
