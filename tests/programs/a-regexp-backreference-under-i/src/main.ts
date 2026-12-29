function matches(pattern: RegExp, value: string): string {
  return pattern.test(value) ? "1" : "0";
}

function each(pattern: RegExp, values: string[]): string {
  let result = "";
  for (const value of values) result += matches(pattern, value);
  return result;
}

const pairs = ["Kk", "K\u212Ak", "K\u212A", "ſs", "Σς", "ßẞ", "ßss", "𐐀𐐨", "𐐀𐐀", "aa", "ab"];

export function canonicalize(): string {
  return each(/^(.)\1$/iu, pairs) + ";" + each(/^(.)\1$/i, pairs) + ";" + each(/^(.)\1$/iv, pairs);
}

export function captures(): string {
  return (
    each(/^\1(.)\1$/iu, ["Kk", "K", "KKS"]) +
    each(/^(\1.)\1$/iu, ["Kk", "K", "KKS"]) +
    each(/^(a|(b))\2$/i, ["a", "aB", "b", "bB", "ba"]) +
    each(/^\k<n>(?<\u006e>.)\k<n>$/iu, ["KK", "ſs", "ab", "K"]) +
    each(/^(?:(?<n>K)|(?<n>S))\k<n>$/iu, ["KK", "Sſ", "Ks", "S", "SS"])
  );
}

export function repeats(): string {
  return (
    each(/^((a)|b)+\2$/i, ["ab", "abA", "ba", "baA", "baa", "abaA"]) +
    each(/^(?:(a)|b)\1$/i, ["a", "ab", "b", "bB", "aA"]) +
    each(/^(?:(.)b|.)\1$/i, ["abB", "a", "abA", "ab", "abb", "xaa"]) +
    each(/^(.+?)\1$/iu, ["KſkS", "ſKsk", "abcabc", "abac", "𐐀a𐐨A"]) +
    each(/^(a)(b)(c)(d)(e)(f)(g)(h)(i)(j)\10$/i, ["abcdefghijJ", "abcdefghija", "abcdefghijj"])
  );
}

export function indices(): string {
  const global = /(.)\1/giu;
  const sticky = /(?<n>.)\k<n>/iyu;
  const text = "𐐀𐐨xKK𐐀𐐀KK";
  let result = "";
  for (const start of [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 14]) {
    global.lastIndex = start;
    sticky.lastIndex = start;
    result += matches(global, text) + global.lastIndex + matches(sticky, text) + sticky.lastIndex + ";";
  }
  return result + each(/^(.)\1.$/iu, ["\ud801\ud801\udc00", "\ud801\ud801x", "𐐀𐐨x"]);
}
