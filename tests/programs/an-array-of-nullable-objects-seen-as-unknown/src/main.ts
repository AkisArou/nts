// A `null` in an array of objects is still `null` where the array is seen as an
// `unknown`. The array says so itself, which on LLVM is a helper this program
// calls nowhere else. The control holds `undefined`, which is what an empty slot
// means without being told.
type Named = { name: string } | null;

function second(value: unknown): string {
  return Array.isArray(value) ? `${value[1] === null} ${value[1] === undefined} ${value.length}` : "none";
}

export function seen(seed: number): string {
  const xs: Named[] = [{ name: "a" }, null];
  if (seed > 3) xs[0] = null;
  return `${second(xs)} ${second(seed)}`;
}
