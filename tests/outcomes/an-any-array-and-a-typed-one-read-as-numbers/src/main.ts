// **Stops by name, where it answered wrong.** One reader, `v as number[]`,
// takes an array built as a `number[]` and one built as an `any[]` which holds
// a string too. The first keeps its elements as doubles, the second as tagged
// values, and the reader is compiled for doubles so the typed array pays
// nothing. C and LLVM read a tag of the second as a number, and the JVM threw a
// `ClassCastException` (#1961).
//
// What lifts it is a copy of the reader per kind of array that arrives. The
// other way, reading every array slot by slot, would slow the typed one.
//
// The control is `tests/programs/an-any-array-read-as-one-kind`, whose `mixed`
// reads the same `any[]` with no typed array beside it.
function first(v: unknown): number {
  return (v as number[])[0]! + 1;
}

const typed: number[] = [5];
const mixed: any[] = [2, "7"];
observe("typed", String(first(typed)));
observe("mixed", String(first(mixed)));
done();
