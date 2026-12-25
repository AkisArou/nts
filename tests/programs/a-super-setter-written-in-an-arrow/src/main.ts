// `super.amount = v` in an arrow runs the base's setter on the enclosing
// receiver, not on the closure object (#1771).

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
  override set amount(value: number) {
    this.written = 100 + value;
  }

  write(value: number): number {
    (() => {
      super.amount = value;
    })();
    return this.written;
  }
}

export function run(input: number): number {
  return new Child(input).write(input + 1);
}
