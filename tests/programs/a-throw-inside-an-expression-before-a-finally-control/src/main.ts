// The control for
// programs/a-throw-inside-an-expression-before-a-finally: the same throws,
// with a `finally` that assigns a variable nothing before it reads. It agreed
// with node before.

class Meter {
  n = 0;
  get level(): number {
    if (this.n > 1) {
      throw new Error("level" + this.n);
    }
    return this.n;
  }
  set level(value: number) {
    if (value > 5) {
      throw new Error("set" + value);
    }
    this.n = value;
  }
}

function start(n: number): Meter {
  const meter = new Meter();
  meter.n = n;
  return meter;
}

// Two compound assignments on an accessor that throws at the second.
export function compound(n: number): string {
  const meter = start(n & 3);
  let seen = "";
  let after = "";
  try {
    seen += "a";
    meter.level++;
    seen += "b";
    meter.level += 3;
    seen += "c";
  } catch (error) {
    seen += (error as Error).message;
  } finally {
    after = "f" + meter.n;
  }
  return seen + after;
}

// The same through a key only the run knows.
export function keyed(n: number, other: boolean): string {
  const meter = start(n & 3);
  const key: "level" | "n" = other ? "n" : "level";
  let seen = "";
  let after = "";
  try {
    meter[key]++;
    seen += "b";
    meter[key] += 3;
    seen += "c";
  } catch (error) {
    seen += (error as Error).message;
  } finally {
    after = "f" + meter.n;
  }
  return seen + after;
}

// No accessor: the check that `error` is an object is the throw.
export function message(n: number): string {
  let seen = "";
  let after = "";
  try {
    if (n > 0) {
      throw new Error("x");
    }
    seen += "a";
  } catch (error) {
    seen += (error as Error).message;
  } finally {
    after = "f";
  }
  return seen + after;
}

// The `finally` runs on a `continue` and a `break` too.
export function loop(n: number): string {
  const meter = start(0);
  let seen = "";
  let after = "";
  for (let i = 0; i < 4; i++) {
    try {
      meter.n = i;
      if (i === (n & 3)) {
        continue;
      }
      seen += meter.level;
      if (i === 3) {
        break;
      }
    } catch (error) {
      seen += "(" + (error as Error).message + ")";
      continue;
    } finally {
      after = "f" + i;
    }
    seen += ".";
  }
  return seen + after;
}
