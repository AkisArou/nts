// The control of `a-reduce-starts-from-the-first-element-there-is`: the array
// has an element at each index.

type Slot = number | undefined;

export function forwards(seed: number): number {
  const items: Slot[] = [seed, undefined, 3];
  return items.reduce((sum, value) => (sum ?? 100) * 2 + (value ?? 50)) ?? -1;
}

export function backwards(seed: number): number {
  const items: Slot[] = [seed, undefined, 3];
  return items.reduceRight((sum, value) => (sum ?? 100) * 2 + (value ?? 50)) ?? -1;
}

export function ofNumbers(seed: number): number {
  return [seed, 2, 3].reduce((sum, value) => sum * 2 + value);
}

export function empty(): string {
  try {
    const items: Slot[] = [];
    items.reduce((sum) => sum);
    return "none";
  } catch (error) {
    return `${error instanceof TypeError}`;
  }
}
