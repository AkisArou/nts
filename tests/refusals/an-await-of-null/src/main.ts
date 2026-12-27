// expect: NTS1001 `null` or `undefined` where what it stands in for is not a reference is not supported by this lowering yet
//
// An await of `null` suspends once and resumes with `null`, as an await of any
// value that is not a thenable does: node answers n + 1. Lowering refuses it,
// because the awaited operand has no reference type for `null` to stand in
// for; `await undefined` is refused the same way (#1825). The control,
// an-await-of-null-control, awaits a resolved promise instead and agrees.
// Found by #1126's route probe for a batch built across an await.
export async function awaitsNull(n: number): Promise<number> {
  await null;
  return n + 1;
}
