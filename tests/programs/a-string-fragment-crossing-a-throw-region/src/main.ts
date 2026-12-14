// The throw is outlined into a cold function: a fact about `check` still
// counts it, one about its hot body finds none, and checkControl's own cold
// throw is not counted as check's.
// expect-ir: c llvm: count call.extern(nts_raise) in check@raises == 1
// expect-ir: c llvm: no call.extern(nts_raise) in hot check@raises
// expect-ir: c llvm: count call.extern(nts_raise) in checkControl@raises == 1
// expect-ir: c llvm: no call.extern(nts_raise) in hot checkControl@raises
function check(i: number, limit: number): number {
  const label = String(i);
  if (i < limit) return i * 2;
  throw new RangeError("index " + label + " out of range " + limit);
}

function checkControl(i: number, limit: number): number {
  if (i < limit) return i * 2;
  const label = String(i);
  throw new RangeError("index " + label + " out of range " + limit);
}

export function fragmentBeforeBranch(n: number): string {
  try {
    return String(check(n, 2));
  } catch (error) {
    return error instanceof RangeError ? error.message : "unexpected exception";
  }
}

export function fragmentAfterBranch(n: number): string {
  try {
    return String(checkControl(n, 2));
  } catch (error) {
    return error instanceof RangeError ? error.message : "unexpected exception";
  }
}
