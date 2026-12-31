// The control for programs/a-throwing-getter-read-without-its-name: the same reads
// of a getter that answers where that one throws. It agreed with node before.

function make(n: number) {
  return {
    b: 1,
    get a(): number {
      if (n > 2) {
        return -7;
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
      return -7;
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
