// One literal in the arm of a conditional returned as an interface, beside a
// class. The object was built as a `Shown` whose table had no `show`: the call
// crashed on C and LLVM and was an `AbstractMethodError` on the JVM.
//
// `tests/programs/a-literal-chosen-behind-an-interface` has the other
// expressions, and its control writes the literal where the interface is
// declared.
interface Shown {
  show(): string;
}

class T {
  t: number;
  constructor(t: number) {
    this.t = t;
  }
  show(): string {
    return "t" + this.t;
  }
}

function make(n: number): Shown {
  return n % 2 === 0
    ? {
        show() {
          return "own";
        },
      }
    : new T(n);
}

export function called(n: number): string {
  return make(0).show() + make(1).show() + make(n | 0).show();
}
