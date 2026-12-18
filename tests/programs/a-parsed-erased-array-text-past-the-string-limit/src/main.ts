// `String(value)` of an erased value keeps its test of the runtime's refusal
// only in a program that can make an erased array. The shape is the
// `printer-erased` benchmark's: printers that may throw beside primitives in
// an `any[]`. Its one erased array is one `JSON.parse` read, whose elements
// the program then makes half the string limit long each, so its text passes
// the limit and throws node's `RangeError`. The parse is typed: an untyped
// `JSON.parse` is not provided yet (`docs/foundations/json.md`). The control
// has no `JSON.parse`, can make no erased array, and its conversion keeps no
// test.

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

interface Parsed {
  rows: string[];
}

/** A parsed array whose two elements are one string half the limit long:
 * its text passes it. One shared string keeps the case within the JVM's heap. */
export function parsedPastTheLimit(): string {
  const parsed = JSON.parse('{"rows": ["a", "b"]}') as Parsed;
  const part = half();
  parsed.rows[0] = part;
  parsed.rows[1] = part;
  return texts([new LeftPrinter(1), new RightPrinter(2), 19, "plain", parsed.rows]);
}

/** A parsed array whose text fits. */
export function parsedWithin(): string {
  const parsed = JSON.parse('{"rows": ["ab", "c"]}') as Parsed;
  return texts([new LeftPrinter(1), new RightPrinter(2), 19, "plain", parsed.rows]);
}
