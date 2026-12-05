// Control for a-devirtualized-object-result. Three concrete receivers keep
// the table call and its object-result adapters.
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

class Second extends Base {
  override result(n: number): Result {
    return new Result(n + 2);
  }
}

class Third extends Base {
  override result(n: number): Result {
    return new Result(n + 3);
  }
}

export function run(n: number): number {
  const values: Base[] = [new Child(), new Second(), new Third()];
  return values[((n | 0) % 3 + 3) % 3].read(n);
}
