// `super.amount` read in an arrow runs the base's getter with the enclosing
// receiver, not the closure object (#1771).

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
  override get amount(): number {
    return 100;
  }

  read(): number {
    return (() => super.amount)();
  }
}

export function run(input: number): number {
  return new Child(input).read();
}
