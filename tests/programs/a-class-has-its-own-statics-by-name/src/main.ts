// `Object.hasOwn(C, "x")` is about C's own statics: what its body declares, a
// field a write through it made, and the names every class has. What it
// inherits is not its own.

class Counter {
  static count = 1;
  static label(): string {
    return "counter";
  }
  static get twice(): number {
    return this.count * 2;
  }
  static put(count: number): void {
    this.count = count;
  }
  static hasCount(): boolean {
    return Object.hasOwn(this, "count");
  }
}
class Clicks extends Counter {}
class Taps extends Counter {
  static override count = 3;
  static note = "taps";
}

export function declared(n: number): string {
  return [
    Object.hasOwn(Counter, "count"),
    Object.hasOwn(Counter, "label"),
    Object.hasOwn(Counter, "twice"),
    Object.hasOwn(Counter, "absent"),
    Object.hasOwn(Taps, "note"),
    Object.hasOwn(Taps, "count"),
    n,
  ].join();
}

export function inherited(n: number): string {
  return [Object.hasOwn(Taps, "label"), Object.hasOwn(Clicks, "twice"), Object.hasOwn(Clicks, "note"), n].join();
}

export function ofEveryClass(n: number): string {
  return [Object.hasOwn(Clicks, "prototype"), Object.hasOwn(Clicks, "length"), Object.hasOwn(Clicks, "name"), n].join();
}

function hasNothing(from: typeof Counter): boolean {
  return Object.hasOwn(from, "absent");
}

export function throughValues(n: number): string {
  return [hasNothing(Counter), hasNothing(Clicks), n].join();
}

export function afterWrite(n: number): string {
  // The first write through `Clicks` gives it the field for good.
  Clicks.put(n);
  return [Object.hasOwn(Clicks, "count"), Clicks.hasCount(), Taps.hasCount(), Clicks.count, Counter.count].join();
}

class Untouched extends Counter {}

export function beforeWrite(n: number): string {
  const before = [Object.hasOwn(Untouched, "count"), Untouched.hasCount(), Untouched.count, n].join();
  if (n < -1e300) Untouched.put(n);
  return before;
}
