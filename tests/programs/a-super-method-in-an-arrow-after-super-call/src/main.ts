// An arrow a derived constructor creates after its `super()` statement uses
// a bound receiver for its whole life, so its `super` compiles (#1771). One
// created before `super()` is refused: tests/refusals/
// a-super-method-in-an-arrow-before-super-call.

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
  result: number;

  constructor(value: number) {
    super(value);
    const read = () => super.score(3);
    this.result = read();
  }

  override score(value: number): number {
    return 100 + value;
  }
}

export function run(input: number): number {
  return new Child(input).result;
}
