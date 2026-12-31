// A `static` getter that throws, read by name inside a `try` and one call below
// it.
//
// The getter had a raising copy and a static setter's write named its own, but
// the read named the plain body: the program ended with "uncaught RangeError:
// big" where node reaches the `catch`.
//
// The one-difference control is
// programs/a-throwing-static-getter-inside-a-try-control, whose getter answers
// instead of throwing.

class Gauge {
  static n = 0;
  static get level(): number {
    if (Gauge.n > 2) {
      throw new RangeError("big");
    }
    return Gauge.n * 10;
  }
}

function read(): number {
  return Gauge.level + 1;
}

export function here(n: number): number {
  Gauge.n = n & 7;
  try {
    return Gauge.level;
  } catch {
    return -1;
  }
}

export function below(n: number): string {
  Gauge.n = n & 7;
  try {
    return String(read());
  } catch (error) {
    return error instanceof RangeError ? error.message : "other";
  }
}
