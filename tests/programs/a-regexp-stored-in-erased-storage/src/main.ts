// A genuine RegExp stored where the entry is read back erased (`unknown`, or a
// union such as `RegExp | string`) is stored as erasure stores it, and the
// read narrows it back through `instanceof RegExp`, which checks the brand.
// Each function stores a literal in one such place and tests it after the
// read; node prints `true` for each RegExp and `not a RegExp` for the rest. The neighbour that must be refused, a
// class instance asserted as a RegExp stored where a RegExp is read back, is
// tests/refusals/a-cast-regexp-instance-stored-without-a-conversion.
function tested(value: unknown): string {
  return value instanceof RegExp ? String(value.test("abc")) : "not a RegExp";
}

export function inAMapOfUnknown(): string {
  const entries = new Map<string, unknown>();
  entries.set("a", /b/);
  return tested(entries.get("a"));
}

export function inARecordOfUnknown(): string {
  const entries: Record<string, unknown> = { a: /b/ };
  entries["c"] = /c/;
  return tested(entries["a"]) + tested(entries["c"]);
}

export function inAMapOfAUnion(): string {
  const entries = new Map<string, RegExp | string>();
  entries.set("a", /b/);
  return tested(entries.get("a"));
}

export function inASetOfAUnion(): string {
  const members = new Set<RegExp | string>();
  members.add("x");
  members.add(/b/);
  let answer = "";
  for (const member of members) answer += tested(member);
  return answer;
}

export function inASetOfAnOptional(): string {
  const members = new Set<RegExp | undefined>();
  members.add(undefined);
  members.add(/b/);
  let answer = "";
  for (const member of members) answer += tested(member);
  return answer;
}

// `concat` appends a value that is not an array as one element: a
// one-element array of the result's type, whose store converts it like an
// array literal's. An array of erased elements has no `concat` helper yet
// (refused by name on its own), so these arms append to arrays whose element
// is a reference, optional or not.
export function concatenatedToAnOptional(): string {
  const list: (RegExp | undefined)[] = [undefined];
  const joined = list.concat(/b/);
  return tested(joined[0]) + tested(joined[1]);
}

export function concatenatedToRegExps(): string {
  const joined = [/x/].concat(/b/);
  return tested(joined[1]) + String(joined.length);
}

// A tagged template's strings array is an array, so `concat` spreads it
// rather than appending it as one element.
function joinedWith(strings: TemplateStringsArray, ..._values: number[]): string {
  const joined = ["x"].concat(strings);
  return joined.join("|") + " " + String(joined.length);
}

export function concatenatedTemplateStrings(): string {
  return joinedWith`a${1}b${2}c`;
}

export function erasedRegexpText(): string {
  const pattern: any = /[\/ç]/ygi;
  return String(pattern);
}

export function erasedRegexpTextControl(): string {
  return "/[\\/ç]/giy";
}

export function erasedRegexpSearchNeedles(): string {
  const pattern: any = /a/;
  let caught = "";
  try { "abc".includes(pattern); }
  catch (error) { if (error instanceof TypeError) caught += "i"; }
  try { "abc".startsWith(pattern); }
  catch (error) { if (error instanceof TypeError) caught += "s"; }
  try { "abc".endsWith(pattern); }
  catch (error) { if (error instanceof TypeError) caught += "e"; }
  return caught + " " + "/a/".indexOf(pattern) + " " + "/a/".lastIndexOf(pattern);
}

export function erasedRegexpSearchNeedlesControl(): string {
  return "ise 0 0";
}
