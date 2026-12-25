// expect: NTS1001 `super` in an arrow a derived constructor creates before its `super()` statement is not supported by this lowering yet
//
// Only a `super()` that is a statement of the constructor's own body is read
// as binding the receiver. One in each branch of an `if` binds it on every
// path here, but the rule does not look inside branches, loops or `try`, so
// an arrow using `super` after them is refused as one created before
// `super()` (#1771).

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
  result: number;

  constructor(value: number, early: boolean) {
    if (early) {
      super(value);
    } else {
      super(value + 1);
    }
    const read = () => super.score(3);
    this.result = read();
  }
}

export function run(input: number): number {
  return new Child(input, input > 0).result;
}
