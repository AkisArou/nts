// The control for programs/a-throwing-static-getter-inside-a-try: the same reads of
// a getter that answers where that one throws. It agreed with node before.

class Gauge {
  static n = 0;
  static get level(): number {
    if (Gauge.n > 2) {
      return -7;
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
