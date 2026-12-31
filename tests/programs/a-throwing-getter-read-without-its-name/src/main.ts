// A getter that throws, run inside a `try` by an expression that does not name
// it: `Object.values`, `Object.entries`, an object spread and an object pattern
// each read every member they take.
//
// The raising analysis asked only property and element accesses which accessors
// they run, so these reads called the getter's plain body and the program ended
// with "uncaught RangeError: big" where node reaches the `catch`.
//
// The one-difference control is
// programs/a-throwing-getter-read-without-its-name-control, whose getter
// answers instead of throwing.

function make(n: number) {
  return {
    b: 1,
    get a(): number {
      if (n > 2) {
        throw new RangeError("big");
      }
      return n * 10;
    },
    get quiet(): number {
      return n + 1;
    },
  };
}

class Box {
  n: number;
  constructor(n: number) {
    this.n = n;
  }
  get a(): number {
    if (this.n > 2) {
      throw new RangeError("big");
    }
    return this.n * 10;
  }
}

function sumOfValues(n: number): number {
  let sum = 0;
  for (const value of Object.values(make(n))) {
    sum += value;
  }
  return sum;
}

function sumOfEntries(n: number): number {
  let sum = 0;
  for (const [key, value] of Object.entries(make(n))) {
    sum += value + key.length;
  }
  return sum;
}

function spread(n: number): number {
  const copy = { ...make(n), c: 5 };
  return copy.a + copy.b + copy.c + copy.quiet;
}

function pattern(box: Box): number {
  const { a, n } = box;
  return a + n;
}

function parameter({ a }: Box): number {
  return a;
}

// The read is in the `try` itself, and the `catch` sees what ran before it.
export function valuesHere(n: number): string {
  const k = n & 7;
  let seen = "";
  try {
    seen += "in ";
    for (const value of Object.values(make(k))) {
      seen += `${value} `;
    }
  } catch (error) {
    seen += error instanceof RangeError ? "caught " : "other ";
  } finally {
    seen += "done";
  }
  return seen;
}

export function entriesHere(n: number): number {
  try {
    return Object.entries(make(n & 7)).length;
  } catch {
    return -1;
  }
}

// The read is one call below the `try`.
export function valuesBelow(n: number): number {
  try {
    return sumOfValues(n & 7);
  } catch {
    return -1;
  }
}

export function entriesBelow(n: number): number {
  try {
    return sumOfEntries(n & 7);
  } catch {
    return -1;
  }
}

export function spreadBelow(n: number): number {
  try {
    return spread(n & 7);
  } catch {
    return -1;
  }
}

export function patternBelow(n: number): number {
  try {
    return pattern(new Box(n & 7));
  } catch {
    return -1;
  }
}

export function parameterBelow(n: number): number {
  try {
    return parameter(new Box(n & 7));
  } catch {
    return -1;
  }
}
