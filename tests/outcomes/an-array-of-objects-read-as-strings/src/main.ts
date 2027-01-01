// **Stops by name, where it answered wrong.** A `Point[]` behind an `any`, read
// as a `string[]`. Every array of references has one kind of slot, so nothing
// said the elements were no strings: C and LLVM read a length out of an object
// and answered 0 where node answers NaN, and the JVM threw a
// `ClassCastException` (#1961). An array of references holds one kind of thing,
// so the first element it has is asked, and only where more than one kind can
// arrive.
//
// What lifts it is a reader that asks each element what it is.
//
// The control reads a `string[]` through the same function.
interface Point {
  x: number;
}

function letters(v: any): number {
  let count = 0;
  for (const s of v as string[]) count += s.length;
  return count;
}

const strings: string[] = ["ab", "c"];
const points: Point[] = [{ x: 1 }];
observe("strings", String(letters(strings)));
observe("points", String(letters(points)));
done();
