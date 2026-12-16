// A base class nothing makes, whose method an allocated subclass reaches
// through `super.m()`. Reachability keeps a dispatch row only for a class
// something makes, and the base's row is never one -- but `super.m()` calls
// the base's body directly, so that body is kept by the call itself.
//
// `describe` is the control: the base declares it, the subclass inherits it
// unchanged, so it is reached through the subclass's own row.

class Base {
  scale(n: number): number {
    return n * 2;
  }

  describe(n: number): number {
    return n + 100;
  }
}

class Derived extends Base {
  override scale(n: number): number {
    return super.scale(n) + 1;
  }
}

export function throughSuper(n: number): number {
  const d: Base = new Derived();
  return d.scale(n);
}

export function inheritedUnchanged(n: number): number {
  const d: Base = new Derived();
  return d.describe(n);
}
