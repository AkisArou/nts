// Guard for a-super-method-called-in-an-arrow: the arrow also reads `this`,
// so it captured the receiver before `super` counted as a use of it.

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
    return (() => this.value + super.score(3))();
  }
}

export function run(input: number): number {
  return new Child(input).read();
}
