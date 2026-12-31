// The control: the same questions of the same objects, with the keys written
// out and each object held at its own type.

class Base {
  a = 1;
  get size(): number {
    return 1;
  }
}
class Derived extends Base {
  b = 2;
}
interface Loose {
  a?: number;
  b?: number;
}
export function written(n: number): string {
  const o = { a: n, b: "b" };
  const made = new Derived();
  const loose: Loose = { b: n };
  if (n > 1) {
    loose.a = undefined;
  }
  return [
    Object.hasOwn(o, "a"),
    "a" in o,
    Object.hasOwn(made, "b"),
    Object.hasOwn(made, "size"),
    "size" in made,
    Object.hasOwn(loose, "a"),
    "a" in loose,
    Object.hasOwn(loose, "b"),
  ].join();
}

// The generic's literals, at the one type each is written at here.
export function optional(n: number): string {
  const source: { a?: number } = n > 1 ? { a: n } : {};
  const copy = { ...source };
  return [Object.hasOwn(source, "a"), Object.hasOwn(copy, "a"), "a" in source].join();
}
