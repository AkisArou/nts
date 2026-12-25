// An arrow that uses only `super` runs the base's method with the enclosing
// receiver. The arrow captured nothing, so its `super.score(3)` passed the
// closure object as the receiver and read its frame as a `Base` (#1771).
// The control makes the same call outside an arrow; the `-reading-this`
// guard's arrow also reads `this`, which always captured the receiver.

class Base {
  value: number;
  written = 0;

  constructor(value: number) {
    this.value = value;
  }

  score(value: number): number {
    return this.value + value;
  }

  get amount(): number {
    return 2 * this.value + 1;
  }

  set amount(value: number) {
    this.written = 3 * value;
  }
}

class Child extends Base {
  override score(value: number): number {
    return 100 + value;
  }

  read(): number {
    return (() => super.score(3))();
  }
}

export function run(input: number): number {
  return new Child(input).read();
}
