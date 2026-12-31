// expect: NTS1001 a property the type does not declare
//
// TypeScript accepts a literal with every member of the interface. It is not
// an instance of the class behind the interface, so it may not take its layout.
export function subject(hour: number): number {
  const time: Temporal.PlainTime = {
    hour,
    minute: 2,
    second: 3,
    millisecond: 4,
    microsecond: 5,
    nanosecond: 6,
    add: () => time,
    subtract: () => time,
    with: () => time,
    until: () => new Temporal.Duration(1),
    since: () => new Temporal.Duration(1),
    round: () => time,
    equals: () => false,
    toString: () => "literal",
    toLocaleString: () => "literal",
    toJSON: () => "literal",
    valueOf(): never {
      throw new TypeError("no primitive value");
    },
    [Symbol.toStringTag]: "Temporal.PlainTime",
  };
  return time.hour;
}

export function control(): number {
  const time: Temporal.PlainTime = new Temporal.PlainTime(1);
  return time.hour;
}
