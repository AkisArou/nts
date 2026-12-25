// Control for a-super-method-called-in-an-arrow: the same `super` call,
// made directly in the method rather than in an arrow.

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
    return super.score(3);
  }
}

export function run(input: number): number {
  return new Child(input).read();
}
