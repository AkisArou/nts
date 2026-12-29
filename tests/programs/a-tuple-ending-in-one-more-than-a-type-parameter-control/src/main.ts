// The control of `a-tuple-ending-in-one-more-than-a-type-parameter`: an array
// of the parameter's own elements, whose type spreads nothing.

function appended<T>(values: T[], last: T): T[] {
  return [...values, last];
}

export function texts(seed: number): string {
  const two = appended([`b${seed}`], "c");
  return `${two.length} ${two[0]} ${two[1]}`;
}

export function toNothing(seed: number): number {
  const one = appended<number>([], seed);
  return one.length + one[0];
}
