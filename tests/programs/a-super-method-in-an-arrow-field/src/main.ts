// An arrow stored by a field initializer uses `super`: its receiver is the
// instance being initialized (#1771).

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
  reader = () => super.score(3);

  override score(value: number): number {
    return 100 + value;
  }
}

export function run(input: number): number {
  return new Child(input).reader();
}
