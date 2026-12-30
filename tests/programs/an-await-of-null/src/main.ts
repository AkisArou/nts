// This standalone await still suspends before returning. The control awaits
// a resolved promise at the same point.
export async function awaitsNull(n: number): Promise<number> {
  await null;
  return n + 1;
}
