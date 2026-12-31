// A program's own class may implement the library's interface. It is not an
// instance of the class behind it, and is read by its own layout.
class Fixed implements Temporal.PlainTime {
  hour = 1;
  minute = 2;
  second = 3;
  millisecond = 4;
  microsecond = 5;
  nanosecond = 6;
  readonly [Symbol.toStringTag] = "Temporal.PlainTime";

  add(): Temporal.PlainTime {
    return new Temporal.PlainTime(1);
  }
  subtract(): Temporal.PlainTime {
    return new Temporal.PlainTime(2);
  }
  with(): Temporal.PlainTime {
    return new Temporal.PlainTime(3);
  }
  until(): Temporal.Duration {
    return new Temporal.Duration(1);
  }
  since(): Temporal.Duration {
    return new Temporal.Duration(2);
  }
  round(): Temporal.PlainTime {
    return new Temporal.PlainTime(4);
  }
  equals(): boolean {
    return false;
  }
  toString(): string {
    return "fixed";
  }
  toLocaleString(): string {
    return "fixed";
  }
  toJSON(): string {
    return "fixed";
  }
  valueOf(): never {
    throw new TypeError("no primitive value");
  }
}

function hourOf(time: Temporal.PlainTime): number {
  return time.hour;
}

export function anImplementingClass(n: number): string {
  const fixed = new Fixed();
  fixed.hour = n;
  return `${hourOf(fixed)} ${fixed instanceof Temporal.PlainTime} ${fixed.toString()}`;
}

export function controlAnInstance(n: number): string {
  const time = new Temporal.PlainTime(Number.isFinite(n) ? Math.abs(Math.trunc(n)) % 24 : 0);
  return `${hourOf(time)} ${time instanceof Temporal.PlainTime} ${time.toString()}`;
}
