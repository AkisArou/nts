// The control of `an-erased-array-text-past-the-string-limit-among-printers`:
// the same printers and primitives in an `any[]`, without the array. The
// program makes no erased array, so `String(value)` of an erased value keeps
// no test of the runtime's refusal (`lower::printed::may_erase_an_array`).

function describe(error: unknown): string {
  return error instanceof RangeError ? error.message : "unexpected exception";
}

class LeftPrinter {
  n: number;
  constructor(n: number) {
    this.n = n;
  }
  toString(): string {
    if (this.n === 13) throw 22;
    return "left";
  }
}

class RightPrinter {
  n: number;
  right: boolean;
  constructor(n: number) {
    this.n = n;
    this.right = true;
  }
  toString(): string {
    if (this.n === 17) throw 23;
    return "right";
  }
}

/** Each value's text length, or the error its conversion threw. */
function texts(values: any[]): string {
  let out = "";
  for (let at = 0; at < values.length; at++) {
    try {
      out += String(String(values[at]).length) + ",";
    } catch (error) {
      out += describe(error) + ",";
    }
  }
  return out;
}

/** The fixture's list without its array: every text short. */
export function withoutTheArray(): string {
  return texts([new LeftPrinter(1), new RightPrinter(2), 19, "plain"]);
}

/** A printer that throws: its throw is caught, not a refusal. */
export function printerThrows(): string {
  return texts([new LeftPrinter(13), new RightPrinter(2), 19, "plain"]);
}
