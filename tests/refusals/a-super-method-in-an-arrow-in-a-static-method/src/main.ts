// expect: NTS1001 `super` in a static member is not supported by this lowering yet
//
// `super.make(...)` in an arrow in a static method runs the base's static
// method with the class as its receiver. `super` uses the receiver as `this`
// does, and an arrow in a static method does not carry that receiver for
// either (#1771), so it is refused as `() => this.seed` is, in the words of
// the keyword written.

class Maker {
  static seed = 7;

  static make(value: number): number {
    return this.seed + value;
  }
}

class Child extends Maker {
  static override seed = 40;

  static build(value: number): number {
    return (() => super.make(value))();
  }
}

export function run(input: number): number {
  return Child.build(input);
}
