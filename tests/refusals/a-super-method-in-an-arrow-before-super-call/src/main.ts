// expect: NTS1001 `super` in an arrow a derived constructor creates before its `super()` statement is not supported by this lowering yet
//
// An arrow a derived constructor creates before its `super()` statement
// captures a receiver that is unbound until `super()` returns. Called
// before then, node throws a ReferenceError; whether it is is a question of
// run order, so the arrow is refused rather than read the unbound receiver
// (#1771; the `this` form is recorded in tests/outcomes/
// an-arrow-reading-this-before-super-does-not-throw). The arrow written
// after `super()` compiles: tests/programs/
// a-super-method-in-an-arrow-after-super-call.

class Base {
  value: number;

  constructor(value: number) {
    this.value = value;
  }

  score(value: number): number {
    return this.value + value;
  }
}

class Child extends Base {
  result = 0;

  constructor(value: number) {
    const read = () => super.score(3);
    let caught = 0;
    try {
      read();
    } catch (error) {
      caught = error instanceof ReferenceError ? 1 : 2;
    }
    super(value);
    this.result = caught * 10 + read();
  }
}

export function run(input: number): number {
  return new Child(input).result;
}
