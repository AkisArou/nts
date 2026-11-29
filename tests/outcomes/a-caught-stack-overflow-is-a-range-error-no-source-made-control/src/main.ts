// run: check
//
// The control of a-caught-stack-overflow-is-a-range-error-no-source-made: the same program with a RangeError made in the source,
// so the program has the class before any stack check, and C agrees with node.
function inCatch(n: number): number {
  try {
    return inCatch(n + 1);
  } catch (e) {
    return e instanceof RangeError ? 1 : 2;
  }
}

function asError(n: number): string {
  try {
    return asError(n + 1);
  } catch (e) {
    return String(e instanceof Error) + " " + (e as Error).message;
  }
}

/** No named cycle: the recursion runs through an unnamed `sort` callback. */
let sorted = 0;
function throughSort(n: number, xs: number[]): number {
  try {
    xs.sort((a, b) => throughSort(n + 1, [a, b]) + a - b);
  } catch (e) {
    if (sorted === 0) sorted = e instanceof RangeError ? 1 : 2;
  }
  return 0;
}

function down(n: number): number {
  return n < 0 ? n : down(n + 1) + 1;
}

console.log(inCatch(0));
console.log(asError(0));
throughSort(0, [3, 1]);
console.log(sorted);
try {
  down(0);
} catch (e) {
  console.log(e instanceof Error, e instanceof RangeError);
}
const made: unknown = new RangeError("control");
console.log(made instanceof RangeError);
