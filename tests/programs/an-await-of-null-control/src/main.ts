// The control for tests/refusals/an-await-of-null (#1825): the same function,
// awaiting a resolved promise where that one awaits `null`.
export async function awaitsNull(n: number): Promise<number> {
  await Promise.resolve(n);
  return n + 1;
}
