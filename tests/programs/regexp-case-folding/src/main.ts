function matches(pattern: RegExp, value: string): string {
  return pattern.test(value) ? "1" : "0";
}

function each(pattern: RegExp, values: string[]): string {
  let result = "";
  for (const value of values) result += matches(pattern, value);
  return result;
}

const WORDS = ["k", "K", "K", "s", "S", "ſ", "9", "_", "é", "!", "𐐀"];
const SHARP_S = ["ß", "ẞ", "ss", "SS"];
const I = ["I", "i", "İ", "ı"];
const SIGMA = ["Σ", "σ", "ς", "s"];
const DESERET = ["𐐀", "𐐨", "\ud801", "\udc00"];

export function legacy(): string {
  return (
    each(/^ß$/i, SHARP_S) + each(/^i$/i, I) + each(/^ı$/i, I) + each(/^İ$/i, I) +
    each(/^σ$/i, SIGMA) + each(/^𐐀$/i, DESERET) + each(/^[a-z]$/i, WORDS)
  );
}

export function unicode(): string {
  return (
    each(/^ß$/iu, SHARP_S) + each(/^i$/iu, I) + each(/^ı$/iu, I) + each(/^İ$/iu, I) +
    each(/^σ$/iu, SIGMA) + each(/^𐐀$/iu, DESERET) + each(/^[a-z]$/iu, WORDS)
  );
}

export function legacyClasses(): string {
  return (
    each(/^\w$/i, WORDS) + each(/^\W$/i, WORDS) + each(/^[\Wk]$/i, WORDS) +
    each(/^[^\Wk]$/i, WORDS) + each(/^[^a-z]$/i, WORDS)
  );
}

export function unicodeClasses(): string {
  return (
    each(/^\w$/iu, WORDS) + each(/^\W$/iu, WORDS) + each(/^[\Wk]$/iu, WORDS) +
    each(/^[^\Wk]$/iu, WORDS) + each(/^[^a-z]$/iu, WORDS)
  );
}

export function properties(): string {
  const values = ["a", "A", "K", "k", "σ", "Σ", "ı", "𐐨", "𐐀", "!", "東京"];
  return (
    each(/^\P{Ll}$/iu, values) + each(/^[^\p{Ll}]$/iu, values) +
    each(/^\P{Ll}$/u, values) + each(/^[^\p{Ll}]$/u, values)
  );
}

export function searches(): string {
  const global = /\uD801\uDC00\u006b/giu;
  const sticky = /[\u{10400}-\u{10401}]\x6b/iyu;
  const text = "𐐨K𐐀k";
  let result = "";
  for (const start of [0, 1, 2, 3]) {
    global.lastIndex = start;
    sticky.lastIndex = start;
    result += matches(global, text) + global.lastIndex + matches(sticky, text) + sticky.lastIndex + ";";
  }
  return result;
}
