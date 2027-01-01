// **Stops by name, where it crashed or answered wrong.** A field typed
// `number[] | string | null` is given an `any` that holds a `string[]`. The
// field's type says a double per slot and the array keeps a pointer, so C and
// LLVM read a pointer as a number and the JVM threw a `ClassCastException`
// (#1961). The program gives a slot an array by a conversion that looks at
// nothing, so the read of the slot looks.
//
// What lifts it is a slot that holds either kind and says which, read at two
// types: a copy of `second` per kind of array that arrives.
//
// The control is
// `tests/programs/a-slot-given-an-any-reads-back-the-array-it-says`, whose
// `field` gives the same slot a `number[]` the same way.
type Numbers = number[] | string | null;

class Slot {
  value: Numbers = null;
}

function second(v: Numbers): string {
  return Array.isArray(v) ? `${v.length} ${String(v[1])}` : String(v);
}

function given(v: any): string {
  const kept = new Slot();
  kept.value = v;
  return second(kept.value);
}

const numbers: any = [1, 2];
const strings: string[] = ["a", "bc"];
const held: any = strings;
observe("numbers", given(numbers));
observe("strings", given(held));
done();
