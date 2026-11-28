// run: check
//
// The control of the-text-of-a-deeply-nested-array-stops-the-program: the same
// join, nested only 4 deep, which the runtime's recursion and node agree on.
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
