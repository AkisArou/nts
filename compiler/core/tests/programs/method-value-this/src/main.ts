// Method reads select the callable where the method is defined.
// The invocation supplies its receiver.

class Plain {
  v = 1;
  get(): number {
    return this.v;
  }
}

class Base {
  v = 1;
  area(): number {
    return this.v;
  }
}

class Derived extends Base {
  area(): number {
    return this.v * 2;
  }
}

/** Nothing overrides `get`: any `Plain` will do, proven at entry. */
export function notOverridden(o: Plain, other: Plain): number {
  const m = o.get;
  return m.call(other);
}

/** The class of `o` selects which `area` runs on `other`. */
export function overridden(o: Base, other: Base): number {
  const m = o.area;
  return m.call(other) + new Derived().area();
}
