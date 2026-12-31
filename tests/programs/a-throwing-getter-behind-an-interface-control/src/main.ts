// The control for programs/a-throwing-getter-behind-an-interface: the same reads of
// a getter that answers where that one throws. It agreed with node before.

interface Pair {
  p: number;
  q: number;
}

class Getter implements Pair {
  p: number;
  constructor(n: number) {
    this.p = n;
  }
  get q(): number {
    if (this.p > 2) {
      return -7;
    }
    return this.p * 10;
  }
}

class Field implements Pair {
  q: number;
  z = 0;
  p = 8;
  constructor(n: number) {
    this.q = n;
  }
}

class Quiet implements Pair {
  p = 3;
  get q(): number {
    return this.p + 30;
  }
}

function read(pair: Pair): number {
  return pair.q + pair.p;
}

function take({ q, p }: Pair): number {
  return q - p;
}

// The read is in the `try` itself.
function here(pair: Pair): string {
  try {
    return String(pair.q) + String(pair.p);
  } catch (error) {
    return error instanceof Error ? error.message : "other";
  }
}

// It is one call below, by name and through a pattern.
function below(pair: Pair): number {
  try {
    return read(pair);
  } catch {
    return -1;
  }
}

function belowPattern(pair: Pair): number {
  try {
    return take(pair);
  } catch {
    return -1;
  }
}

export function getterHere(n: number): string {
  return here(new Getter(n & 7));
}

export function fieldHere(n: number): string {
  return here(new Field(n & 7));
}

export function quietHere(): string {
  return here(new Quiet());
}

export function getterBelow(n: number): number {
  return below(new Getter(n & 7));
}

export function fieldBelow(n: number): number {
  return below(new Field(n & 7));
}

export function getterBelowPattern(n: number): number {
  return belowPattern(new Getter(n & 7));
}

export function fieldBelowPattern(n: number): number {
  return belowPattern(new Field(n & 7));
}
