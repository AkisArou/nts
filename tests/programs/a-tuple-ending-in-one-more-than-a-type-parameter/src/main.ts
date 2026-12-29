// `[...T, U]` has as many positions as `T` gives it, so what its slots hold is
// the copy's to say: a `[string]` for an empty `T` and a `string`. The control
// returns an array of the elements, whose type spreads nothing.

function append<T extends unknown[], U>(values: T, last: U): [...T, U] {
  return [...values, last];
}

export function toNothing(seed: number): string {
  const empty: [] = [];
  const one = append(empty, `a${seed}`);
  return `${one.length} ${one[0]} ${Array.isArray(one)} ${empty.length}`;
}

export function aNumberToNothing(seed: number): number {
  const empty: [] = [];
  return append(empty, seed)[0] + 1;
}

export function toOneOfItsKind(seed: number): string {
  const one: [string] = [`b${seed}`];
  const two = append(one, "c");
  return `${two.length} ${two[0]} ${two[1]}`;
}

export function twice(seed: number): string {
  const empty: [] = [];
  const two = append(append(empty, "a"), `b${seed}`);
  return `${two.length} ${two.join("|")}`;
}
