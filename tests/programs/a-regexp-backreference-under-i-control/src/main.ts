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
  return each(/^(.)\1$/u, pairs) + ";" + each(/^(.)\1$/, pairs) + ";" + each(/^(.)\1$/v, pairs);
}

export function captures(): string {
  return (
    each(/^\1(.)\1$/u, ["Kk", "K", "KKS"]) +
    each(/^(\1.)\1$/u, ["Kk", "K", "KKS"]) +
    each(/^(a|(b))\2$/, ["a", "aB", "b", "bB", "ba"]) +
    each(/^\k<n>(?<\u006e>.)\k<n>$/u, ["KK", "ſs", "ab", "K"]) +
    each(/^(?:(?<n>K)|(?<n>S))\k<n>$/u, ["KK", "Sſ", "Ks", "S", "SS"])
  );
}

export function repeats(): string {
  return (
    each(/^((a)|b)+\2$/, ["ab", "abA", "ba", "baA", "baa", "abaA"]) +
    each(/^(?:(a)|b)\1$/, ["a", "ab", "b", "bB", "aA"]) +
    each(/^(?:(.)b|.)\1$/, ["abB", "a", "abA", "ab", "abb", "xaa"]) +
    each(/^(.+?)\1$/u, ["KſkS", "ſKsk", "abcabc", "abac", "𐐀a𐐨A"]) +
    each(/^(a)(b)(c)(d)(e)(f)(g)(h)(i)(j)\10$/, ["abcdefghijJ", "abcdefghija", "abcdefghijj"])
  );
}

export function indices(): string {
  const global = /(.)\1/gu;
  const sticky = /(?<n>.)\k<n>/yu;
  const text = "𐐀𐐨xKK𐐀𐐀KK";
  let result = "";
  for (const start of [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 14]) {
    global.lastIndex = start;
    sticky.lastIndex = start;
    result += matches(global, text) + global.lastIndex + matches(sticky, text) + sticky.lastIndex + ";";
  }
  return result + each(/^(.)\1.$/u, ["\ud801\ud801\udc00", "\ud801\ud801x", "𐐀𐐨x"]);
}
