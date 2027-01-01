// The control of an-inherited-static-method-runs-with-its-subclass: the same
// calls, through the class that declares each body.

class Base {
  static value = 1;
  static tag(): string {
    return "base";
  }
  static read(): number {
    return this.value;
  }
  static through(n: number): string {
    return this.tag() + (this.read() + n);
  }
  static defaulted(n: number, extra = this.value): number {
    return n * 10 + extra;
  }
  static inAnArrow(xs: readonly number[]): string {
    return xs.map((x) => x * this.value).join();
  }
  static pair<T>(second: T): [string, T] {
    return [this.tag(), second];
  }
}

class Derived extends Base {
  static override value = 2;
  static override tag(): string {
    return "derived";
  }
  static override read(): number {
    return this.value;
  }
}

export function field(): string {
  return Base.read() + "," + Derived.read();
}

export function methods(n: number): string {
  return Base.through(n);
}

export function parameters(n: number): string {
  return Base.defaulted(n) + "," + Base.defaulted(n, 7);
}

export function arrows(n: number): string {
  return Base.inAnArrow([n, 1]);
}

export function signatures(n: number): string {
  const [own, first] = Base.pair(n);
  return own + first;
}
