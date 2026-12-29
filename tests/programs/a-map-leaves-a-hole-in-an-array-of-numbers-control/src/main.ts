// The control of `a-map-leaves-a-hole-in-an-array-of-numbers`: every index the
// walk comes to has an element.

type Slot = number | undefined;

function there(values: readonly unknown[]): string {
  let shown = "";
  for (let at = 0; at < values.length; at++) shown += at in values ? "x" : ".";
  return shown;
}

export function overEachElement(seed: number): string {
  const items: Slot[] = [undefined, seed, undefined, 3];
  const doubled = items.map((value) => (value === undefined ? 0 : value * 2));
  return `${there(doubled)} ${doubled.length}`;
}

export function nothingShortened(seed: number): number {
  const source = [seed, 20, 30, 40];
  const mapped = source.map((value) => value);
  return mapped.length * 10 + source.length;
}

export function anotherShortened(seed: number): string {
  const source = [seed, 20, 30];
  const other = ["a", "b", "c", "d"];
  const mapped = source.map((value) => {
    other.pop();
    return value + 1;
  });
  return `${there(mapped)} ${other.length}`;
}
