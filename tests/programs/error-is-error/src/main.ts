// `Error.isError(value)`: whether the value is an error object, asked of a
// value whose type says nothing, and of one whose type already says.

class Coded extends RangeError {
  readonly code: number;
  constructor(message: string, code: number) {
    super(message);
    this.code = code;
  }
}

class Lookalike {
  name = "Error";
  message = "not one";
}

function make(kind: number): unknown {
  switch (kind % 12) {
    case 0:
      return new Error("plain");
    case 1:
      return new TypeError("type");
    case 2:
      return new Coded("coded", kind);
    case 3:
      return new Lookalike();
    case 4:
      return { name: "Error", message: "" };
    case 5:
      return "Error";
    case 6:
      return kind;
    case 7:
      return null;
    case 8:
      return undefined;
    case 9:
      return [new Error("in an array")];
    case 10:
      return () => new Error("made");
    default:
      return new AggregateError([1], "many");
  }
}

export function asked(kind: number): boolean {
  return Error.isError(make(kind & 15));
}

/** The control. */
export function tested(kind: number): boolean {
  return make(kind & 15) instanceof Error;
}

export function caught(kind: number): string {
  try {
    if ((kind & 3) === 0) throw kind;
    throw make(kind & 3);
  } catch (error) {
    return Error.isError(error) ? "an error" : "something else";
  }
}

export function stated(code: number): boolean {
  return Error.isError(new Coded("stated", code)) && !Error.isError(new Lookalike()) && !Error.isError(code);
}
