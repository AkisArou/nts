// A loop that reads its elements through one load of their array's storage
// (`hir::array_storage`) reads a hole as `undefined`, and what it stores
// elsewhere is an element: the hole's mark does not travel with the value.
// The control's array holds an `undefined` in each hole's place.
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
  const values: (number | string | undefined)[] = [seed, , "a", seed + 1, ,];
  const into = new Tally();
  tally(values, into);
  const kept = [into.last];
  return `${into.sum} ${into.texts} ${into.absent} ${0 in kept} ${1 in values} ${4 in values}`;
}
