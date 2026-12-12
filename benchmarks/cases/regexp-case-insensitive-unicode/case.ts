// Case-insensitive matching under `u`: words in three scripts, matched in
// any case, including the characters only Unicode folding makes equal (the
// Kelvin sign K with k, long s ſ with s, final sigma ς with σ and Σ). Each
// character of the pattern compiles to its whole case class, and the
// Cyrillic class to its closure, so nothing is folded while matching.
//
// Only `test` with `g` is used: each successful call moves `lastIndex` to
// the end of a match, so the checksum sees every match's end.
//
// The inputs vary per round, as in `case-convert`, so no result is a
// compile-time constant.

const BASE =
  "Σοφία ΣΟΦΊΑ σοφία KELVIN Kelvin kelvin Moſt MOST most ΠΌΛΙΣ πόλις " +
  "Москва МОСКВА москва Ленинград мост ";

export function count(seed: number): number {
  const base = BASE + String(seed | 0);
  const inputs: string[] = [];
  for (let i = 0; i < 16; i++) {
    inputs.push(base + String(i) + base);
  }

  const words = /σοφία|kelvin|most|πόλις|москва|[а-я]+град/giu;
  let total = 0;
  for (let round = 0; round < 64; round++) {
    const s = inputs[round % 16]!;
    words.lastIndex = 0;
    while (words.test(s)) {
      total = (total * 31 + words.lastIndex) | 0;
    }
  }
  return total;
}

/** The input the harness calls `count` with (see `case-convert`). */
export const seed = 3;
