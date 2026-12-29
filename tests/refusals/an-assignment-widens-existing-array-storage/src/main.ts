// expect: an array of `string` where an array of `Object` is wanted, whose representation is unknown
// A name declared at an array type with no representation, written later or
// through a default, would alias the string array it is given.
class Holder {
  constructor(public parts: string[]) {}
}

export function assigned(n: number): number {
  const parts: string[] = ["a", "b"];
  let wide: Object[];
  wide = parts;
  wide.push(new Holder(parts));
  return parts.length + n;
}

export function defaulted(n: number): number {
  const parts: string[] = ["a", "b"];
  const [wide = parts]: [Object[]?] = [];
  wide.push(new Holder(parts));
  return parts.length + n;
}

class Box<T> {
  items: T[] = [];
  widen(): number {
    const wide: Object[] = this.items as Object[];
    return wide.length;
  }
}

export function instantiated(n: number): number {
  return new Box<string>().widen() + n;
}

export function control(n: number): number {
  const parts: string[] = ["a", "b"];
  let alias: string[];
  alias = parts;
  alias.push("c");
  const [other = parts]: [string[]?] = [];
  return parts.length + other.length + n;
}
