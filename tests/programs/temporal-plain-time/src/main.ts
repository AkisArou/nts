// `Temporal.PlainTime` and the durations it answers, each member against
// node's own Temporal.
function hours(n: number): number {
  return Number.isFinite(n) ? Math.abs(Math.trunc(n)) % 24 : 0;
}

function sixtieth(n: number): number {
  return Number.isFinite(n) ? Math.abs(Math.trunc(n)) % 60 : 0;
}

function sample(n: number): Temporal.PlainTime {
  return new Temporal.PlainTime(hours(n), sixtieth(n * 7), sixtieth(n * 11), 7, 80, 900);
}

export function constructed(n: number): string {
  return new Temporal.PlainTime(hours(n)).toString();
}

export function constructedWithEveryField(n: number): string {
  return sample(n).toString();
}

export function constructedOutOfRange(n: number): string {
  try {
    return new Temporal.PlainTime(n, 0).toString();
  } catch (error) {
    return error instanceof RangeError ? "RangeError" : "another error";
  }
}

export function fields(n: number): number {
  const time = sample(n);
  return (
    time.hour * 1e6 +
    time.minute * 1e4 +
    time.second * 100 +
    time.millisecond +
    time.microsecond / 1000 +
    time.nanosecond / 1e6
  );
}

export function parsed(n: number): string {
  const hour = String(hours(n)).padStart(2, "0");
  return Temporal.PlainTime.from(`2024-02-29T${hour}:05:06.5+01:00`).toString();
}

export function parsedWrong(n: number): string {
  try {
    return Temporal.PlainTime.from(`${hours(n)}:99`).toString();
  } catch (error) {
    return error instanceof RangeError ? "RangeError" : "another error";
  }
}

export function fromFields(n: number): string {
  return Temporal.PlainTime.from({ hour: 20 + hours(n), minute: 30 }).toString();
}

export function fromFieldsRejecting(n: number): string {
  const options: Temporal.OverflowOptions = { overflow: "reject" };
  try {
    return Temporal.PlainTime.from({ hour: 20 + hours(n) }, options).toString();
  } catch (error) {
    return error instanceof RangeError ? "RangeError" : "another error";
  }
}

export function added(n: number): string {
  return sample(n).add({ hours: 5, minutes: sixtieth(n) }).toString();
}

export function subtracted(n: number): string {
  return sample(n).subtract("PT1H30M").toString();
}

export function until(n: number): string {
  return sample(n).until("13:00").toString();
}

export function sinceInMinutes(n: number): string {
  const rest = sample(n).since(new Temporal.PlainTime(3, 30), {
    largestUnit: "minute",
    smallestUnit: "minute",
    roundingMode: "halfExpand",
  });
  return `${rest.toString()} ${rest.minutes} ${rest.sign} ${rest.blank}`;
}

export function rounded(n: number): string {
  const time = sample(n);
  const quarter = time.round({ smallestUnit: "minute", roundingIncrement: 15 });
  return `${time.round("hour").toString()} ${quarter.toString()}`;
}

export function compared(n: number): number {
  return Temporal.PlainTime.compare(sample(n), "12:00");
}

export function equal(n: number): boolean {
  return sample(n).equals(new Temporal.PlainTime(hours(n), sixtieth(n * 7)));
}

export function printed(n: number): string {
  const time = sample(n);
  return `${time} ${String(time)} ${time.toJSON()} ${time.toString({ fractionalSecondDigits: 3 })}`;
}
