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
