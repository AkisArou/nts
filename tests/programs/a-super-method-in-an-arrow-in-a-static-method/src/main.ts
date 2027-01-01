// `super.make(...)` in an arrow in a static method runs the base's static
// method with the class around the arrow as its receiver.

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
