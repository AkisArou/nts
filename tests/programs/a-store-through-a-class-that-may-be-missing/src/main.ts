// A store through a class that may be missing evaluates the class, then the
// value, and then throws node's TypeError; the class was never evaluated, so the
// store went through. A read before the store asks first. The control writes
// the same fields of an object.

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

class Gauge {
  static level = 1;
  static #peak = 0;
  static get peak(): number {
    return Gauge.#peak;
  }
  static set peak(value: number) {
    log += "set";
    Gauge.#peak = value;
  }
}
function maybe(n: number): typeof Gauge | undefined {
  log += "m";
  return n > 1 ? Gauge : undefined;
}

export function workedOut(n: number): string {
  Gauge.level = 1;
  return attempt(() => (maybe(n)!.level = note(4))) + Gauge.level;
}
export function throughASetter(n: number): string {
  Gauge.peak = 0;
  return attempt(() => (maybe(n)!.peak = note(n))) + Gauge.peak;
}
export function readFirst(n: number): string {
  Gauge.level = 1;
  return attempt(() => (maybe(n)!.level += note(4))) + attempt(() => maybe(n)!.level++) + Gauge.level;
}
export function inAPattern(n: number): string {
  Gauge.level = 1;
  return attempt(() => ([maybe(n)!.level] = [note(7)])) + Gauge.level;
}
export function inALoop(n: number): string {
  Gauge.level = 1;
  return (
    attempt(() => {
      for (maybe(n)!.level of [3, 4]) log += "b";
    }) + Gauge.level
  );
}
export function byAString(n: number): string {
  Gauge.level = 1;
  return attempt(() => (maybe(n)!["level"] = note(2))) + Gauge.level;
}

const dial = { level: 1 };
function object(n: number): { level: number } | undefined {
  log += "m";
  return n > 1 ? dial : undefined;
}
export function control(n: number): string {
  dial.level = 1;
  return (
    attempt(() => (object(n)!.level = note(4))) +
    attempt(() => (object(n)!.level += note(4))) +
    attempt(() => ([object(n)!.level] = [note(7)])) +
    dial.level
  );
}
