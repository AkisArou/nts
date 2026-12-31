// A getter that throws, read inside a `try` through an interface that one class
// implements with the getter and another with a field at another position.
//
// The interface's property is no accessor, so the raising analysis said the read
// runs none. The copy of `read` for `Getter` then called the getter's plain body
// and the program ended with "uncaught Error: big" where node reaches the
// `catch`.
//
// The one-difference control is
// programs/a-throwing-getter-behind-an-interface-control, whose getter answers
// instead of throwing.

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
      throw new Error("big");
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
