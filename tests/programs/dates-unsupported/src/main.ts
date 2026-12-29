// UTC formatting is the control for the local calendar operations below.
export function formatted(ms: number): number {
  const date = new Date(ms);
  return Number.isNaN(date.getTime()) ? -1 : date.toISOString().length;
}

// **A timezone database.** The `getFullYear` family reads a *local* calendar,
// which would make one program answer differently on two machines. Refused by
// name rather than answered in UTC and called close enough.
export function localYear(ms: number): number {
  return new Date(ms).getFullYear();
}

export function localHours(ms: number): number {
  return new Date(ms).getHours();
}

export function theOffset(ms: number): number {
  return new Date(ms).getTimezoneOffset();
}

