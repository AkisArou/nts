// expect: NTS1001 a static member of a class held in a value, where one class it may be is evaluated more than once
//
// `Left` and `Right` never meet, and fit each other's type. Each is given to an
// arrow's result, where the compiler does not follow which class arrives, so a
// value of one may be the other for all it knows, and no name stands for
// either. Refused though nothing could go wrong: #2005. The control holds a
// class of a shape no other has.
export function left(n: number): string {
  class Left {
    static kind(): string {
      return "left";
    }
  }
  const pick = (at: number): typeof Left => Left;
  return pick(n).kind() + n;
}
export function right(n: number): string {
  class Right {
    static kind(): string {
      return "right";
    }
  }
  const pick = (at: number): typeof Right => Right;
  return pick(n).kind() + n;
}

export function alone(n: number): string {
  class Alone {
    static cut(): string {
      return "alone";
    }
  }
  const pick = (at: number): typeof Alone => Alone;
  return pick(n).cut() + n;
}
