// `an-array-of-nullable-objects-seen-as-unknown` with `undefined` in place of
// `null`.
type Named = { name: string } | undefined;

function second(value: unknown): string {
  return Array.isArray(value) ? `${value[1] === null} ${value[1] === undefined} ${value.length}` : "none";
}

export function seen(seed: number): string {
  const xs: Named[] = [{ name: "a" }, undefined];
  if (seed > 3) xs[0] = undefined;
  return `${second(xs)} ${second(seed)}`;
}
