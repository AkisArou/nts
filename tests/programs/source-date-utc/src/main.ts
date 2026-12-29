export function utc(year: number, month: number, day: number): number {
  return Date.UTC(year, month, day, 3, 4, 5, 6);
}

export function utcDefaults(year: number): number {
  return Date["UTC"](year);
}

export function explicitUndefined(year: number): boolean {
  return Number.isNaN(Date.UTC(year, undefined));
}

export function timestampControl(ms: number): number {
  return new Date(ms).getTime();
}

export function calendar(ms: number): string {
  const d = new Date(ms);
  return `${d.getUTCFullYear()}-${d.getUTCMonth()}-${d.getUTCDate()}-${d.getUTCDay()}`;
}

export function time(ms: number): string {
  const d = new Date(ms);
  return `${d.getUTCHours()}:${d.getUTCMinutes()}:${d.getUTCSeconds()}.${d.getUTCMilliseconds()}`;
}

export function format(ms: number): string {
  const d = new Date(ms);
  const utc = d.toUTCString();
  return Number.isNaN(d.getTime()) ? utc : `${d.toISOString()} | ${utc}`;
}

export function invalidFormat(): string {
  try {
    return new Date(NaN).toISOString();
  } catch (error) {
    return error instanceof RangeError ? "RangeError" : "other error";
  }
}

export function signedZero(): number {
  return 1 / new Date(-1000).getUTCMilliseconds();
}

export function shadow(year: number): number {
  const Date = { UTC(value: number): number { return value + 1; } };
  return Date.UTC(year);
}
