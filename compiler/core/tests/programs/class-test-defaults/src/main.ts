// Two faces read through a class test. `Held`'s own layout has the field, so
// the default arm reads it; no class holds `Bare`'s where `Bare` does, so its
// default answers a constant and reads nothing. A hole reaches both.
interface Held {
  x: number;
}
class HeldHere {
  x: number;
  constructor(x: number) {
    this.x = x;
  }
}
class HeldLater {
  tag = 1;
  x: number;
  constructor(x: number) {
    this.x = x;
  }
}

interface Bare {
  y: number;
}
class BareLater {
  tag = 1;
  y: number;
  constructor(y: number) {
    this.y = y;
  }
}
class BareLast {
  tag = 1;
  other = 2;
  y: number;
  constructor(y: number) {
    this.y = y;
  }
}

function readHeld(from: Held): number {
  return from.x;
}

function readBare(from: Bare): number {
  return from.y;
}

export function run(seed: number): number {
  const held = new Array<Held>(3);
  held[0] = new HeldHere(seed);
  held[1] = new HeldLater(seed);
  const bare = new Array<Bare>(3);
  bare[0] = new BareLater(seed);
  bare[1] = new BareLast(seed);
  return readHeld(held[seed]!) + readBare(bare[seed]!);
}
