// An arrow using `super`, returned from its method and called afterwards,
// keeps the receiver it captured (#1771).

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

  reader(): () => number {
    return () => super.score(3);
  }
}

export function run(input: number): number {
  const read = new Child(input).reader();
  return read() + read();
}
