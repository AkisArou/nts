// Literal patterns under `u`: property escapes, code-point sets and
// surrogate pairs. Each subject has a control that differs from it in one
// thing (the flag, the text's plane, or the way the set is spelled), and
// every result is a string of booleans and indices to compare with node.
function matches(pattern: RegExp, value: string): string {
  return pattern.test(value) ? "1" : "0";
}

function each(pattern: RegExp, values: string[]): string {
  let result = "";
  for (const value of values) result += matches(pattern, value);
  return result;
}

// Letters in four scripts and two planes, digits, a lone surrogate and a
// mark, so every set below meets members and non-members on both paths.
const TEXTS = [
  "abc", "Zoë", "Σοφία", "東京", "𐐀𐐨", "𝒜", "42", "\ud801", "\udc00", "é", "é", "",
];

/** `\p{L}`, a large set, against the same text of ASCII letters only. */
export function letters(): string {
  return each(/^\p{L}+$/u, TEXTS) + each(/\p{L}/u, TEXTS);
}

export function lettersControl(): string {
  return each(/^[A-Za-z]+$/u, TEXTS) + each(/[A-Za-z]/u, TEXTS);
}

/** `\P{L}` and `[^\p{L}]` spell one set; a class of both is everything. */
export function negated(): string {
  return each(/^\P{L}+$/u, TEXTS) + each(/^[^\p{L}]+$/u, TEXTS) + each(/^[\p{L}\P{L}]+$/u, TEXTS);
}

/** The aliases of one property name the same set. */
export function aliases(): string {
  return (
    each(/^\p{Lu}/u, TEXTS) + each(/^\p{gc=Lu}/u, TEXTS) + each(/^\p{General_Category=Uppercase_Letter}/u, TEXTS) +
    each(/^\p{Script=Greek}+$/u, TEXTS) + each(/^\p{sc=Grek}+$/u, TEXTS) +
    each(/^\p{scx=Hani}+$/u, TEXTS) + each(/^\p{Script_Extensions=Deseret}+$/u, TEXTS) +
    each(/\p{Mn}/u, TEXTS) + each(/\p{ASCII}/u, TEXTS) + each(/^\p{Any}*$/u, TEXTS)
  );
}

/** Under `u` a pair is one character and a lone surrogate is one too. */
export function pairs(): string {
  return (
    each(/^.$/u, TEXTS) + each(/^..$/u, TEXTS) + each(/^[^a]$/u, TEXTS) +
    each(/\udc00/u, ["𐐀", "\udc00", "x\udc00"]) + each(/\ud801/u, ["𐐀", "\ud801", "\ud801x"]) +
    each(/^\u{10400}$/u, ["𐐀", "\u{10400}"]) + each(/^𐐀$/u, ["𐐀", "\ud801"]) +
    each(/^[𐐀-𐐏]+$/u, ["𐐀𐐁", "𐐐", "\ud801"])
  );
}

/** The same patterns without `u` read code units. */
export function pairsControl(): string {
  return (
    each(/^.$/, TEXTS) + each(/^..$/, TEXTS) + each(/^[^a]$/, TEXTS) +
    each(/\udc00/, ["𐐀", "\udc00", "x\udc00"]) + each(/\ud801/, ["𐐀", "\ud801", "\ud801x"]) +
    each(/^𐐀$/, ["𐐀", "\ud801"])
  );
}

/** A search under `u` advances by code point and never starts inside a pair. */
export function searches(): string {
  const letter = /\p{L}/gu;
  const any = /./gu;
  const trail = /[\udc00-\udfff]/gu;
  let result = "";
  for (const start of [0, 1, 2, 3]) {
    letter.lastIndex = start;
    any.lastIndex = start;
    trail.lastIndex = start;
    result += matches(letter, "𐐀x𐐁") + letter.lastIndex + matches(any, "𐐀x𐐁") + any.lastIndex +
      matches(trail, "𐐀x\udc01") + trail.lastIndex + ";";
  }
  return result;
}

export function searchesControl(): string {
  const any = /./g;
  const trail = /[\udc00-\udfff]/g;
  let result = "";
  for (const start of [0, 1, 2, 3]) {
    any.lastIndex = start;
    trail.lastIndex = start;
    result += matches(any, "𐐀x𐐁") + any.lastIndex + matches(trail, "𐐀x\udc01") + trail.lastIndex + ";";
  }
  return result;
}

/** A sticky search under `u` from inside a pair starts at its lead. */
export function sticky(): string {
  const point = /\u{10400}/uy;
  let result = "";
  for (const start of [0, 1, 2]) {
    point.lastIndex = start;
    result += matches(point, "𐐀x") + point.lastIndex;
  }
  return result;
}

/** Repeated property runs, counted by where each ends. */
export function runs(): string {
  const words = /[\p{L}\p{M}]+/gu;
  const text = "naïve café: Σοφία и 東京 𐐀𐐨𐐩 é 42";
  let result = "";
  while (words.test(text)) result += words.lastIndex + ",";
  return result;
}

// A lone lead beside the units an escape after it could name.
const LEADS = ["\ud8001", "\ud800d", "\ud800A", "\ud800x41", "\ud800\udc00", "1", "\ud800"];

/** An escaped lead that no escaped trail follows is one character, and the
 *  escape after it is read on its own. */
export function escapes(): string {
  return (
    each(/^\uD800\d$/u, LEADS) + each(/^\uD800\u0041$/u, LEADS) + each(/^\uD800\x41$/u, LEADS) +
    each(/^[\uD800\d]+$/u, LEADS) + each(/^\uD800\uDC00$/u, LEADS)
  );
}

/** The same lead spelled as a code point, which never pairs. */
export function escapesControl(): string {
  return (
    each(/^\u{D800}\d$/u, LEADS) + each(/^\u{D800}\u0041$/u, LEADS) + each(/^\u{D800}\x41$/u, LEADS) +
    each(/^[\u{D800}\d]+$/u, LEADS) + each(/^\u{D800}\u{DC00}$/u, LEADS)
  );
}

// A wide and a narrow subject, long enough that a scan shows.
const LONG = ["東京".repeat(64), "abc".repeat(64), ""];

/** A pattern no subject can match: its set has no members. */
export function nothing(): string {
  const global = /\P{Any}/gu;
  global.lastIndex = 3;
  return (
    each(/[]/, LONG) + each(/\P{Any}/u, LONG) + each(/[^\p{Any}]/u, LONG) + each(/x[]/u, LONG) +
    matches(global, LONG[0]!) + global.lastIndex
  );
}

/** The same patterns with one member, the first character of each subject. */
export function nothingControl(): string {
  const global = /[東a]/gu;
  global.lastIndex = 3;
  return (
    each(/[東a]/, LONG) + each(/[東a]/u, LONG) + each(/[東a]/u, LONG) + each(/[東a][東a]/u, LONG) +
    matches(global, LONG[0]!) + global.lastIndex
  );
}
