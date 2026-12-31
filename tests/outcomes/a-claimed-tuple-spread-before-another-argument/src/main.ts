// **A longer array spread as a tuple, with an argument after it, stops by name.**
//
// The argument after the spread goes where the array ends, which the call
// decides from the tuple type. For an array of another length than the type
// says, the call used to pass the wrong ones: node prints `1,2,9` and nts
// printed `1,9,0`.
//
// The control is the first two calls, whose array is as long as its type, and
// `tests/programs/a-spread-of-an-array-cast-to-a-shorter-tuple`, where the
// spread is last. What lifts it is a call that takes its count at run time.
function three(a = 0, b = 0, c = 0): string {
  return a + "," + b + "," + c;
}
const parts: number[] = [1, 2];
observe("built", three(...([1, 2] as [number, number]), 9));
observe("as long", three(...(parts as [number, number]), 9));
observe("longer", three(...(parts as [number]), 9));
done();
