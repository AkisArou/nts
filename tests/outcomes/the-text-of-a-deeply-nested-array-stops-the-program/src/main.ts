// run: check
//
// A runtime helper that recurses: an array's text joins each element's text,
// and the C runtime's join (`nts_array_to_string`) walks a nested array by
// recursing in C, where no compiled stack check runs. It refuses past 64
// levels, so the program stops at 100 where node prints the text's length,
// and at ten million, where node's own join runs out of stack and throws a
// RangeError the program catches. The control,
// the-text-of-a-deeply-nested-array-stops-the-program-control, nests 4 deep.
function nest(depth: number): unknown[] {
  let value: unknown[] = [1];
  for (let i = 0; i < depth; i++) value = [value];
  return value;
}
function joined(depth: number): string {
  try {
    return String(String(nest(depth)).length);
  } catch (error) {
    return error instanceof RangeError ? "RangeError" : "other error";
  }
}
console.log(joined(4));
console.log(joined(100));
console.log(joined(10000000));
