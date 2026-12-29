// `holes-read-in-a-viewed-loop` over an array with no holes.
// expect-ir: c llvm: elements in loops of tally are viewed

class Tally {
  sum = 0;
  texts = 0;
  absent = 0;
  last: unknown = null;
}

function tally(values: (number | string | undefined)[], into: Tally): void {
  for (let i = 0; i < values.length; i++) {
    const value = values[i];
    into.last = value;
    if (value === undefined) into.absent = into.absent + 1;
    else if (typeof value === "string") into.texts = into.texts + 1;
    else into.sum = into.sum + value;
  }
}

export function read(seed: number): string {
  const values: (number | string | undefined)[] = [seed, undefined, "a", seed + 1, undefined];
  const into = new Tally();
  tally(values, into);
  const kept = [into.last];
  return `${into.sum} ${into.texts} ${into.absent} ${0 in kept} ${1 in values} ${4 in values}`;
}
