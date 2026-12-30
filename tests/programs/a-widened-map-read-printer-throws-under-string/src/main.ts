// run: check
// `String(value)` of a read through a Map's narrow view, after a wider alias
// stored an object whose `toString` throws: node catches the error. The
// view's `number` is a claim (`hir::claims`), so the read converts as the
// erased value it is, through lowering's own conversion and its exception
// wiring (`lower::string_builtins`). Before, the claim's late rewrite called
// the runtime's printer with no raise test: the pending error was dropped and
// C crashed on the null text it returned.
//
// The control, `anUnknownMapPrinted`, differs in one thing: the map is made a
// `Map<string, unknown>`, so its own view is the erased one. At n = 0 both
// store a number and print it.

class Printer {
  toString(): string {
    throw new Error("printer");
  }
}

export function aNumberMapPrinted(n: number): string {
  const narrow = new Map<string, number>();
  const wide: Map<string, unknown> = narrow;
  wide.set("key", n ? new Printer() : n);
  let out = "";
  try {
    for (const value of narrow.values()) out += String(value);
  } catch {
    return "caught";
  }
  return out;
}

export function anUnknownMapPrinted(n: number): string {
  const narrow = new Map<string, unknown>();
  const wide: Map<string, unknown> = narrow;
  wide.set("key", n ? new Printer() : n);
  let out = "";
  try {
    for (const value of narrow.values()) out += String(value);
  } catch {
    return "caught";
  }
  return out;
}

// expect-ir: c llvm jvm: no call.extern(nts_to_primitive) in provedNumberMap
// expect-ir: c llvm jvm: no call.extern(nts_raising) in provedNumberMap
export function provedNumberMap(n: number): number {
  const values = new Map<string, number>();
  const wide: Map<string, unknown> = values;
  wide.set("key", n);
  let sum = 0;
  for (const value of values.values()) sum += value + 1;
  return sum;
}

export function provedNumberMapControl(n: number): number {
  return n + 1;
}
