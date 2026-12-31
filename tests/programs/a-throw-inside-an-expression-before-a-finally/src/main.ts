// A throw in the middle of an expression, inside a `try` whose `finally` assigns
// a variable the code after the throw reads.
//
// The `finally` is lowered in place on the path that throws, and what it assigned
// was still bound when lowering went back to the path that does not. That path
// then read a value defined only on the other one: invalid HIR, and no output.
// Reading `(e as Error).message` can throw there, and so can a getter in a
// compound assignment.
//
// The one-difference control is
// programs/a-throw-inside-an-expression-before-a-finally-control: its `finally`
// assigns a variable nothing before it reads.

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
  try {
    seen += "a";
    meter.level++;
    seen += "b";
    meter.level += 3;
    seen += "c";
  } catch (error) {
    seen += (error as Error).message;
  } finally {
    seen += "f" + meter.n;
  }
  return seen;
}

// The same through a key only the run knows.
export function keyed(n: number, other: boolean): string {
  const meter = start(n & 3);
  const key: "level" | "n" = other ? "n" : "level";
  let seen = "";
  try {
    meter[key]++;
    seen += "b";
    meter[key] += 3;
    seen += "c";
  } catch (error) {
    seen += (error as Error).message;
  } finally {
    seen += "f" + meter.n;
  }
  return seen;
}

// No accessor: the check that `error` is an object is the throw.
export function message(n: number): string {
  let seen = "";
  try {
    if (n > 0) {
      throw new Error("x");
    }
    seen += "a";
  } catch (error) {
    seen += (error as Error).message;
  } finally {
    seen += "f";
  }
  return seen;
}

// The `finally` runs on a `continue` and a `break` too.
export function loop(n: number): string {
  const meter = start(0);
  let seen = "";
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
      seen += "f" + i;
    }
    seen += ".";
  }
  return seen;
}
