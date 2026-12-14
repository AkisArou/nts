// `\p{L}` under `u`: every run of letters, in any script, in mixed text.
// The set is General_Category=Letter, about 140,000 code points in some
// 700 ranges, so a matcher that tests ranges one by one pays for every
// non-letter it rejects. Half the inputs are Latin-1 only, so they are
// one-byte strings and the one-byte path runs; the other half mix ASCII,
// Latin-1, Greek, Cyrillic, CJK and a supplementary-plane letter
// (Deseret), so the BMP lookup and surrogate-pair decoding run. Digits,
// spaces and punctuation end each run.
//
// Only `test` with `g` is used: each successful call moves `lastIndex` to
// the end of a run, so the checksum sees every run's end.
//
// The inputs vary per round, as in `case-convert`, so no result is a
// compile-time constant.

const NARROW =
  "naïve café 2024: déjà vu, Ægir & Øre; résumé 42 ÆØÅ ÿ façade ";
const WIDE =
  "naïve café 2024: Σοφία, Москва и 東京 — 𐐀𐐨𐐩 ŉ; résumé 42 ÆØÅ żółć ﬁne ";

export function count(seed: number): number {
  const narrow = NARROW + String(seed | 0);
  const wide = WIDE + String(seed | 0);
  const inputs: string[] = [];
  for (let i = 0; i < 16; i++) {
    const base = i % 2 === 0 ? narrow : wide;
    inputs.push(base + String(i) + base);
  }

  const letters = /\p{L}+/gu;
  let total = 0;
  for (let round = 0; round < 64; round++) {
    const s = inputs[round % 16]!;
    letters.lastIndex = 0;
    while (letters.test(s)) {
      total = (total * 31 + letters.lastIndex) | 0;
    }
  }
  return total;
}

/** The input the harness calls `count` with (see `case-convert`). */
export const seed = 3;
