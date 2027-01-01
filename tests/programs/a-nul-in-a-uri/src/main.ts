// A NUL is a character like any other to the four URI builtins: it is escaped as
// `%00`, and `%00` decodes to it.
//
// Each asks whether a character is in a set of ASCII ones, and C's `strchr`
// answers yes for a NUL, which it takes for the end of the set. So `encodeURI`
// and `encodeURIComponent` left a NUL as it was, and `decodeURI` left `%00`
// escaped as though it were a separator.
//
// The control puts U+0001 where the NUL was.

function units(text: string): string {
  const all: number[] = [];
  for (let at = 0; at < text.length; at++) all.push(text.charCodeAt(at));
  return all.join(" ");
}

export function nul(n: number): string {
  const text = "a" + String.fromCharCode(0) + n;
  return units(encodeURI(text)) + "|" + units(encodeURIComponent(text)) + "|" +
    units(decodeURI("%00" + n)) + "|" + units(decodeURIComponent("%00" + n));
}

export function nulControl(n: number): string {
  const text = "a" + String.fromCharCode(1) + n;
  return units(encodeURI(text)) + "|" + units(encodeURIComponent(text)) + "|" +
    units(decodeURI("%01" + n)) + "|" + units(decodeURIComponent("%01" + n));
}

// A character of the set, which `encodeURI` and `decodeURI` leave alone.
export function reserved(n: number): string {
  const text = "a;" + n;
  return encodeURI(text) + "|" + encodeURIComponent(text) + "|" +
    decodeURI("%3B" + n) + "|" + decodeURIComponent("%3B" + n);
}
