// Past the end of a `null[]` an element is `undefined`, although the element
// type names no value but `null`. The slot has a tag, which answers `typeof` and
// both comparisons. The control reads elements the array has.

function filled(count: number): null[] {
  const values: null[] = [];
  for (let at = 0; at < count; at++) values.push(null);
  return values;
}

export function pastTheEnd(seed: number): string {
  const values = filled(3);
  const at = seed > 0 ? 3 : 4;
  return `${typeof values[at]} ${values[at] === undefined} ${values[at] === null} ${values[at] !== null} ${values[at] == null}`;
}

export function held(seed: number): string {
  const values = filled(2);
  const value = values[seed > 0 ? 2 : 1];
  return `${typeof value} ${value === undefined}`;
}
