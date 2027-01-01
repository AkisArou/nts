// A class in a function is made again by every call, and its statics still ask
// for it: no class is a TypeError, or undefined behind a `?.`. They ran without
// asking. The control is the same class made once: each fits the other's type,
// and only the one made once has an identity to compare with.

let log = "";
function note(n: number): number {
  log += "v" + n;
  return n + 1;
}
function attempt(run: () => unknown): string {
  log = "";
  try {
    return String(run()) + "|" + log;
  } catch (error) {
    return (error as Error).name + ": " + (error as Error).message + "|" + log;
  }
}

export function called(n: number): string {
  class Local {
    static kind(): string {
      return "local";
    }
  }
  const pick = (at: number): typeof Local | undefined => {
    log += "p";
    return at > 1 ? Local : undefined;
  };
  return attempt(() => pick(n)!.kind()) + attempt(() => pick(n)?.kind());
}
export function stored(n: number): string {
  class Tally {
    static count = 4;
  }
  const pick = (at: number): typeof Tally | undefined => {
    log += "p";
    return at > 1 ? Tally : undefined;
  };
  return attempt(() => (pick(n)!.count = note(n))) + attempt(() => pick(n)!.count);
}

class Once {
  static kind(): string {
    return "once";
  }
}
function once(n: number): typeof Once | undefined {
  log += "p";
  return n > 1 ? Once : undefined;
}
export function control(n: number): string {
  return attempt(() => once(n)!.kind()) + attempt(() => once(n)?.kind());
}

class Shape {
  static sides = 0;
  static outline(): string {
    return "shape" + this.sides;
  }
}
class Square extends Shape {
  static override sides = 4;
  static override outline(): string {
    return "square" + this.sides;
  }
}
function describe(shape: typeof Shape): string {
  return shape.outline() + shape.sides;
}
export function amongOthers(n: number): string {
  class Made extends Shape {
    static override sides = 7;
    static override outline(): string {
      return "made" + this.sides;
    }
  }
  Made.sides = n;
  return [describe(Made), describe(Shape), describe(Square)].join();
}
