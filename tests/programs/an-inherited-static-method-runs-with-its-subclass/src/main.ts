// `B.m()`, where `m` is declared in `A`, runs `A`'s body with `this` being `B`.
//
// Every arm ran with `this` being `A`, so a counter, a factory or a registry
// written once in a base class answered for the base alone. The control,
// an-inherited-static-method-runs-with-its-subclass-control, calls the same
// bodies through the class that declares them.

class Base {
  static value = 1;
  static tag(): string {
    return "base";
  }
  static read(): number {
    return this.value;
  }
  // A method that names no receiver itself and calls one that does.
  static through(n: number): string {
    return this.tag() + (this.read() + n);
  }
  static defaulted(n: number, extra = this.value): number {
    return n * 10 + extra;
  }
  static destructured({ extra = this.value }: { extra?: number }): number {
    return extra;
  }
  static element(): number {
    return this["value"];
  }
  static inAnArrow(xs: readonly number[]): string {
    return xs.map((x) => x * this.value).join();
  }
  static returnsAnArrow(): () => string {
    return () => this.tag() + this.value;
  }
  static nested(n: number): number {
    const by = this.value;
    function sum(x: number): number {
      return x <= 0 ? 0 : by + sum(x - 1);
    }
    return sum(n & 3);
  }
  static factorial(n: number): number {
    return n <= 1 ? this.value : n * this.factorial(n - 1);
  }
  static pair<T>(second: T): [string, T] {
    return [this.tag(), second];
  }
  static overloaded(x: number): string;
  static overloaded(x: string): string;
  static overloaded(x: number | string): string {
    return this.tag() + (typeof x === "number" ? String(x + 1) : x);
  }
  static *steps(n: number): Generator<number> {
    for (let i = 0; i < n; i++) yield this.value * i;
  }
  static get doubled(): number {
    return this.value * 2;
  }
  static fail(n: number): number {
    if (this.value > 1) throw new RangeError(this.tag() + n);
    return n;
  }
}

class Derived extends Base {
  static override value = 2;
  static override tag(): string {
    return "derived";
  }
}

// Declares nothing, so it answers as Base does.
class Plain extends Base {}

// Two levels up, and what it reads is one level up.
class Leaf extends Derived {}

export function field(): string {
  return Base.read() + "," + Derived.read() + "," + Plain.read() + "," + Leaf.read();
}

export function methods(n: number): string {
  return Base.through(n) + "," + Derived.through(n) + "," + Plain.through(n) + "," + Leaf.through(n);
}

export function parameters(n: number): string {
  return (
    Base.defaulted(n) + "," + Derived.defaulted(n) + "," + Derived.defaulted(n, 7) +
    "," + Derived.destructured({}) + "," + Derived.destructured({ extra: 9 })
  );
}

export function keys(): string {
  return Derived.element() + "," + Base["read"]() + "," + Derived["read"]() + "," + Derived.doubled;
}

export function arrows(n: number): string {
  const later = Derived.returnsAnArrow();
  return Base.inAnArrow([n, 1]) + "|" + Derived.inAnArrow([n, 1]) + "|" + later() + Base.returnsAnArrow()();
}

export function bodies(n: number): string {
  return Base.nested(n) + "," + Derived.nested(n) + "," + Base.factorial(4) + "," + Leaf.factorial(4);
}

export function signatures(n: number): string {
  const [own, first] = Derived.pair(n);
  const [base, second] = Base.pair("s");
  return own + first + base + second + Derived.overloaded(n) + Derived.overloaded("q");
}

export function generators(n: number): string {
  const seen: number[] = [];
  for (const x of Derived.steps((n & 3) + 1)) seen.push(x);
  for (const x of Base.steps(3)) seen.push(x);
  return seen.join();
}

export function throwing(n: number): string {
  try {
    return String(Base.fail(n)) + String(Derived.fail(n));
  } catch (error) {
    return error instanceof RangeError ? error.message : "other";
  }
}
