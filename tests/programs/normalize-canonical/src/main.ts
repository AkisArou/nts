// `normalize` to NFC and NFD only, so a backend that ships its tables per
// program carries the canonical tables alone: the JVM's runtime jar holds
// `NtsNormalize` and its tables, and neither the compatibility classes nor
// anything naming them.
//
// The strings sit behind long prefixes, past the runtime's 256-unit stack
// buffer: a quick-check "maybe" that composes back to itself (`q` and U+0301
// compose to nothing, so NFC keeps them) answers the input, and one that
// changes late makes the output only then, copying the prefix. Each answer is
// printed as its length and a digest of its units.

const digest = (s: string): string => {
  let h = 0x811c9dc5 | 0;
  for (let i = 0; i < s.length; i++) {
    h = Math.imul(h ^ s.charCodeAt(i), 0x01000193);
  }
  return String(s.length) + ":" + (h >>> 0).toString(16);
};

const repeat = (unit: string, count: number): string => {
  let out = "";
  for (let i = 0; i < count; i++) {
    out += unit;
  }
  return out;
};

// Endings: kept by NFC ("q" and U+0301), composed ("e" and U+0301), reordered
// (U+0301 before U+0323), and a Hangul syllable NFD splits.
const ENDINGS = ["q\u0301", "e\u0301", "a\u0301\u0323", "\uD55C", "\u00E9"];

export function behind(seed: number): string {
  const count = 250 + ((seed | 0) % 3) * 10;
  const prefixes = [repeat("\u03B1", count), repeat("a", count), repeat("\u00E9", count)];
  const out: string[] = [];
  for (const prefix of prefixes) {
    for (const ending of ENDINGS) {
      const s = prefix + ending + prefix;
      out.push(digest(s.normalize("NFC")) + "/" + digest(s.normalize("NFD")));
    }
  }
  return out.join(" ");
}

export function short(seed: number): string {
  const s = ENDINGS[(seed | 0) % ENDINGS.length]!;
  return digest(s.normalize("NFC")) + "/" + digest(s.normalize("NFD")) + "/" + digest(s.normalize());
}
