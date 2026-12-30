// The control for an-await-of-null awaits a resolved promise at the same point.
export async function awaitsNull(n: number): Promise<number> {
  await Promise.resolve(n);
  return n + 1;
}
