// `normalize` over composed Latin-1 text, as text is written: NFC answers it
// unchanged, NFD takes each accented letter apart into a letter and a mark,
// and the compatibility forms also rewrite the micro sign and the fraction.
//
// Every round normalizes one input to all four forms, so each row measures
// NFC, NFD, NFKC and NFKD together; the inputs vary per round, as in
// `case-convert`, for its reason. No C++ column: normalizing in C++ means
// ICU, a different program rather than a reference. Java's
// `java.text.Normalizer` is the same function over this text, so there is
// a Java column.

const BASE = "Café Ünïcödé naïve façade Straße ÀÉÎÕÜ µ ½ ";

export function convert(seed: number): number {
  const base = BASE + String(seed | 0);
  const inputs: string[] = [];
  for (let i = 0; i < 16; i++) {
    inputs.push(base + String(i));
  }

  let total = 0;
  for (let round = 0; round < 64; round++) {
    const s = inputs[round % 16]!;
    const nfc = s.normalize("NFC");
    const nfd = s.normalize("NFD");
    const nfkc = s.normalize("NFKC");
    const nfkd = s.normalize("NFKD");
    total = (total + nfc.length + nfd.length + nfkc.length + nfkd.length) | 0;
    total = (total + nfc.charCodeAt(nfc.length - 1) + nfd.charCodeAt(1)) | 0;
    total = (total + nfkc.charCodeAt(nfkc.length - 1) + nfkd.charCodeAt(1)) | 0;
  }
  return total;
}

/** The input the harness calls `convert` with (see `case-convert`). */
export const seed = 3;
