// run: check
// A template's substitution of a read through a Map's narrow view, after a
// wider alias stored a symbol: `ToString` of a symbol throws a `TypeError`,
// and node catches it. The view's `number` is a claim (`hir::claims`), so the
// read converts as the erased value it is, and an implicit conversion tests
// for a symbol where an explicit `String` spells it (`lower::string_builtins`).
// Before, the claim's late rewrite spelled it as `String` does: "Symbol(label)".
//
// The control, `aSymbolSpelled`, differs in one thing: `String(value)` in
// place of `${value}`, which spells a symbol in node too. At n = 0 both store
// a number and print it. `aNumberInterpolated` stores only numbers, so the
// contents proof licenses its read, and the substitution is the number's own
// formatting with no symbol test.

export function aSymbolInterpolated(n: number): string {
  const narrow = new Map<string, number>();
  const wide: Map<string, unknown> = narrow;
  wide.set("key", n ? Symbol("label") : n);
  let out = "";
  try {
    for (const value of narrow.values()) out += `${value}`;
  } catch {
    return "caught";
  }
  return out;
}

export function aSymbolSpelled(n: number): string {
  const narrow = new Map<string, number>();
  const wide: Map<string, unknown> = narrow;
  wide.set("key", n ? Symbol("label") : n);
  let out = "";
  try {
    for (const value of narrow.values()) out += String(value);
  } catch {
    return "caught";
  }
  return out;
}

export function aNumberInterpolated(n: number): string {
  const narrow = new Map<string, number>();
  const wide: Map<string, unknown> = narrow;
  wide.set("key", n);
  let out = "";
  try {
    for (const value of narrow.values()) out += `${value}`;
  } catch {
    return "caught";
  }
  return out;
}
