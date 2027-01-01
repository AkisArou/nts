// run: check
//
// `(typeof Base)[]` that only ever holds one subclass reaches that subclass's
// statics, and a receiver that is a call runs once. Kept apart from
// tests/programs/the-one-class-a-value-holds-answers-for-its-own-statics
// because the JVM declines storing a subclass's constructor in an array of the
// base's (NTS4001, #867).

class Coin {
  static worth = 1;
  static kind(): string {
    return "coin";
  }
  static raise(by: number): number {
    this.worth += by;
    return this.worth;
  }
}
class Medal extends Coin {
  static override worth = 2;
  static override kind(): string {
    return "medal";
  }
}

const held: (typeof Coin)[] = [Medal];
let picked = 0;
function pick(): typeof Coin {
  picked++;
  return held[0]!;
}

export function indexed(n: number): string {
  return held[0]!.kind() + held[0]!["kind"]() + n;
}

export function evaluatedOnce(n: number): string {
  picked = 0;
  Medal.worth = 2;
  const kind = pick().kind();
  const raised = pick().raise(pick().worth + n);
  const before = pick().worth++;
  return [kind, raised, before, Medal.worth, Coin.worth, picked].join();
}

export function thrown(n: number): string {
  const missing = (): typeof Coin => {
    if (n > 0) throw new RangeError("none");
    return held[0]!;
  };
  try {
    return missing().kind();
  } catch (error) {
    return (error as Error).message;
  }
}

class Card {
  static kind(): string {
    return "card";
  }
}
class Ace extends Card {
  static override kind(): string {
    return "ace";
  }
}
const both: (typeof Card)[] = [Ace, Card];

// The control: the list holds both.
export function either(n: number): string {
  return both[0]!.kind() + both[1]!.kind() + n;
}
