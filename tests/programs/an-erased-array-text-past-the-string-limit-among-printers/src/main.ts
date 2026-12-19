// `String(value)` of an erased value keeps its test of the runtime's refusal
// only in a program that can make an erased array
// (`lower::printed::may_erase_an_array`). The shape is the `printer-erased`
// benchmark's: printers that may throw beside primitives in an `any[]`. Here
// the program erases one array of its own into that list, whose two elements
// are one string half the string limit long, so its text passes the limit
// and throws node's `RangeError`. The control is the same list without the
// array: it can make no erased array, and its conversion keeps no test.
//
// This guards the narrowing, not the runtime's refusal: a compiler that kept
// every erased conversion's test passes it too
// (`an-array-text-past-the-string-limit` guards the refusal).

const limit = 536870888;

function describe(error: unknown): string {
  return error instanceof RangeError ? error.message : "unexpected exception";
}

/** Half the limit, built where it is used so no constant holds it. */
function half(): string {
  const quarter = "x".repeat(limit / 4);
  return quarter + quarter;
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

/** An erased array whose two elements are one string half the limit long:
 * its text passes it. One shared string keeps the case within the JVM's heap. */
export function arrayPastTheLimit(): string {
  const part = half();
  const rows: string[] = [part, part];
  return texts([new LeftPrinter(1), new RightPrinter(2), 19, "plain", rows]);
}

/** An erased array whose text fits. */
export function arrayWithin(): string {
  const rows: string[] = ["ab", "c"];
  return texts([new LeftPrinter(1), new RightPrinter(2), 19, "plain", rows]);
}
