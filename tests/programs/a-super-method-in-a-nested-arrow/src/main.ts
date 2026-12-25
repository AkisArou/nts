// A `super` two arrows deep: the outer arrow captures the method's receiver
// for the inner one, which captures it from the outer (#1771).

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
    return (() => (() => super.score(3))())();
  }
}

export function run(input: number): number {
  return new Child(input).read();
}
