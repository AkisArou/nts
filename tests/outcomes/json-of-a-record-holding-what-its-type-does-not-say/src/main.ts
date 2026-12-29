// A `Record<string, number>` is a `Record<string, unknown>` too, and through
// that type any value is written to it. The writer of the first stops by name
// at an entry that is not a number; it once wrote the string's address as one.
// Node writes each entry by its own kind, which here would cost every record of
// numbers a test for each kind there is.
//
// The control writes the same string and reads it through the wider type
// (tests/programs/json-of-a-record-written-through-a-wider-one).
function widen(table: Record<string, unknown>): void {
  table["z"] = "wide";
}

const read: Record<string, number> = { a: 1 };
const wider: Record<string, unknown> = read;
widen(wider);
observe("through the wider type (control)", JSON.stringify(wider));
observe("through its own", JSON.stringify(read));
done();
