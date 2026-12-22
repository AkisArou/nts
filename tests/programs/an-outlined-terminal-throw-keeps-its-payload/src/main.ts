// The terminal arm passes the error into a cold body. The caught control
// uses the same payload and must still deliver it to the caller's handler.
// expect-ir: c llvm: count call.extern(nts_uncaught) in check == 1
// expect-ir: c llvm: no call.extern(nts_uncaught) in hot check
function check(error: RangeError, n: number): number {
  if (n !== 4093) return n + 1;
  error.name = "RangeError";
  error.message = "bad input 4093";
  throw error;
}

export function terminal(n: number): number {
  return check(new RangeError("bad input"), n);
}

export function caught(n: number): string {
  try {
    check(new RangeError("bad input"), n === 0 ? 4093 : n);
    return "returned";
  } catch (error) {
    return error instanceof RangeError ? error.message : "unexpected exception";
  }
}
