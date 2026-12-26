// run: check
// backend: jvm
//
// `outcomes/a-widened-map-read-through-its-original-view-loop`, on the JVM.
// A guard. A wide alias stores a string; this reads it back through the
// original numeric view, in a loop. The view's `number` is a claim no proof
// licenses (a writer stored a string), so the read keeps its run-time type and
// `String(value)` answers from its tag, as node does (`hir::claims`). It used
// to unerase at the view's type and print the string's address as a double.
// Control: tests/programs/array-from-widened-map-values, directOriginalViewLoop.
// Only the allocation's declared value type changes in that control.
// Observe equality, so a misread pointer's address does not enter the record.

export function throughOriginalViewLoop(n: number): string {
 const narrow = new Map<string, number>();
 const wide: Map<string, unknown> = narrow;
 wide.set("key", "copied:" + String(n));
 let result = ""; for (const value of narrow.values()) result += String(value); return result === "copied:" + String(n) ? "match" : "mismatch";
}
