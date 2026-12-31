// `Temporal.PlainTime` wherever a class of the program may stand: a base, a
// union arm, an element, an erased value, a constructor and its static method
// held as values.
function hours(n: number): number {
  return Number.isFinite(n) ? Math.abs(Math.trunc(n)) % 24 : 0;
}

class Slot extends Temporal.PlainTime {
  readonly label: string;

  constructor(hour: number, label: string) {
    super(hour, 30);
    this.label = label;
  }

  half(): boolean {
    return this.minute === 30;
  }
}

export function aSubclass(n: number): string {
  const slot = new Slot(hours(n), "s");
  const own = slot instanceof Slot;
  const base = slot instanceof Temporal.PlainTime;
  return `${slot.label} ${slot.hour} ${slot.half()} ${slot.toString()} ${own} ${base}`;
}

export function aBaseIsNotItsSubclass(n: number): boolean {
  const time: Temporal.PlainTime = new Temporal.PlainTime(hours(n));
  return time instanceof Slot;
}

export function anArray(n: number): string {
  const times: Temporal.PlainTime[] = [new Temporal.PlainTime(3), new Slot(hours(n), "x")];
  return times.map((time) => time.hour).join(",");
}

export function aMap(n: number): number {
  const times = new Map<string, Temporal.PlainTime>();
  times.set("a", new Temporal.PlainTime(hours(n)));
  return times.get("a")?.hour ?? -1;
}

function show(value: Temporal.PlainTime | string): string {
  return typeof value === "string" ? value : value.toJSON();
}

export function aUnion(n: number): string {
  return show("text") + show(new Temporal.PlainTime(hours(n)));
}

function describe(value: unknown): string {
  if (value instanceof Temporal.PlainTime) return `time ${value.hour}`;
  if (value instanceof Temporal.Duration) return `duration ${value.hours}`;
  return typeof value;
}

export function erased(n: number): string {
  const time: unknown = new Temporal.PlainTime(hours(n));
  const values = [time, new Slot(1, "y"), new Temporal.Duration(0, 0, 0, 0, 2), n, null];
  return `${values.map((value) => describe(value)).join(" ")} ${typeof time} ${time === time}`;
}

export function theConstructorAsAValue(n: number): number {
  const Time = Temporal.PlainTime;
  return new Time(hours(n)).hour;
}

export function aStaticMethodAsAValue(n: number): string {
  const from = Temporal.PlainTime.from;
  return from({ hour: hours(n) }).toString();
}

function traced(trace: string[], name: string, value: number): number {
  trace.push(name);
  return value;
}

export function argumentsRunInOrder(n: number): string {
  const trace: string[] = [];
  const time = new Temporal.PlainTime(
    traced(trace, "hour", hours(n)),
    traced(trace, "minute", 1),
  );
  return `${trace.join(",")} ${time.toString()}`;
}

export function argumentsPastTheLastAreDropped(n: number): string {
  const trace: string[] = [];
  // @ts-expect-error: one more argument than the library declares
  const time = new Temporal.PlainTime(hours(n), 2, 3, 4, 5, 6, traced(trace, "past", 7));
  const parsed = Temporal.PlainTime.from(
    { hour: hours(n) },
    undefined,
    // @ts-expect-error: the library declares two parameters
    traced(trace, "again", 8),
  );
  return `${time.toString()} ${parsed.toString()} ${trace.join(",")}`;
}
