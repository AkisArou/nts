// `a-refused-module-append-keeps-its-binding` with the string in a field of the
// object a method runs on: `this.s += HALF` refused past the string limit,
// caught inside the method, and the field read and appended to again.
//
// The `catch` is a jump inside the method, so the load of `this.s` is not
// taken across it: the field keeps its own reference, and after the throw it
// still holds the string it held before.

const HALF = "x".repeat(268435446);

class Holder {
  s = "";

  grow(seed: number): number {
    this.s = HALF + String.fromCharCode(96 + seed);
    if (this.s.charCodeAt(this.s.length - 1) !== 96 + seed) {
      return -1;
    }
    let caught = 0;
    try {
      this.s += HALF;
    } catch (error) {
      caught = error instanceof RangeError ? 1 : 0;
    }
    this.s += "y";
    return this.s.length * 4 + caught * 2 + (this.s.charCodeAt(this.s.length - 2) === 96 + seed ? 1 : 0);
  }
}

const HOLDER = new Holder();

export function work(seed: number): number {
  return HOLDER.grow(seed);
}
