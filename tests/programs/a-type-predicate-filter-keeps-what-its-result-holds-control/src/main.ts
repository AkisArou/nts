// The control of `a-type-predicate-filter-keeps-what-its-result-holds`: the
// result holds what the array walked holds.

type Mixed = string | number | null | undefined;

export function mixed(seed: number): string {
  const values: Mixed[] = ["a", seed, null, "b", undefined, seed + 0.5, "c"];
  const found: Mixed[] = values.filter((value): boolean => typeof value === "string");
  return `${found.join("|")} ${found.length}`;
}

export function texts(seed: number): string {
  const found = ["a", `${seed}`, "b"].filter((value) => value !== "a");
  return found.join("|");
}

export function numbers(seed: number): number {
  const found = [seed, 1, seed + 0.5].filter((value) => value > 1);
  return found.length;
}
