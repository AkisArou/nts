// A single concrete receiver lets the native backend call result directly.
// The unused kind override gives result a separate slot from the closure entry.
class Result {
  constructor(public value: number) {}
}

abstract class Base {
  kind(): number {
    return 0;
  }

  abstract result(n: number): Result;

  read(n: number): number {
    return this.result(n).value;
  }
}

class Child extends Base {
  override kind(): number {
    return 1;
  }

  override result(n: number): Result {
    return new Result(n + 1);
  }
}

export function run(n: number): number {
  return new Child().read(n);
}
