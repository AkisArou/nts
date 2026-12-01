// The index is the only difference between overwriting and appending.
class Element {
  readonly value: number;

  constructor(value: number) {
    this.value = value;
  }
}

export function writeReferenceSlot(n: number): number {
  const elements: (object | undefined)[] = [undefined, new Element(10)];
  const replacement = new Element(20);
  const at = n === 1 ? 1 : 2;
  elements[at] = replacement;
  if (elements[at] !== replacement) throw new Error("wrong element stored");
  return elements.length;
}

// A concrete class uses a pointer slot. The object-typed case above uses a tag.
export function writeManagedSlot(n: number): number {
  const elements: (Element | undefined)[] = [undefined, new Element(10)];
  const replacement = new Element(20);
  const at = n === 1 ? 1 : 2;
  elements[at] = replacement;
  if (elements[at] !== replacement) throw new Error("wrong element stored");
  return elements.length;
}
