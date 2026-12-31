// A class expression is evaluated wherever it is written, not only as a
// binding's initializer: an argument, an assignment, an operand, a returned
// value, an element or a property. Evaluating one runs its static fields and
// blocks, so each function here counts them.
//
// `asInitializer` is the control: the binding form, which
// tests/programs/a-class-expression-runs-its-statics covers.

let bumped = 0;

function bump(): number {
  bumped = bumped + 1;
  return bumped;
}

function take(c: unknown): number {
  return c === undefined ? 1 : 0;
}

let held: unknown;

export function asInitializer(n: number): number {
  bumped = 0;
  const C = class {
    static first = bump();
    static {
      bump();
    }
  };
  return bumped * 10 + C.first + n * 0;
}

export function asArgument(n: number): number {
  bumped = 0;
  const absent = take(
    class {
      static first = bump();
      static {
        bump();
      }
    },
  );
  return bumped * 10 + absent + n * 0;
}

export function asAssignment(n: number): number {
  bumped = 0;
  held = class {
    static first = bump();
    static {
      bump();
    }
  };
  return bumped * 10 + take(held) + n * 0;
}

/** Runs the statics only where the operand is evaluated. */
export function asOperand(n: number): number {
  bumped = 0;
  const k =
    n > 1
      ? class {
          static {
            bump();
          }
        }
      : undefined;
  return bumped * 10 + (k === undefined ? 1 : 0);
}

function make(): unknown {
  return class {
    static {
      bump();
    }
  };
}

/** Each call evaluates the class again. */
export function asReturnedValue(n: number): number {
  bumped = 0;
  const same = make() === make();
  return bumped * 10 + (same ? 1 : 0) + n * 0;
}

export function asElementAndProperty(n: number): number {
  bumped = 0;
  const items: unknown[] = [
    class {
      static {
        bump();
      }
    },
  ];
  const record: { value: unknown } = {
    value: class {
      static {
        bump();
      }
    },
  };
  return bumped * 10 + take(items[0]) + take(record.value) + n * 0;
}
