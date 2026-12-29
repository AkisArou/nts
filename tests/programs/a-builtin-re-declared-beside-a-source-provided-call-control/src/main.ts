// The control for `a-builtin-re-declared-beside-a-source-provided-call`: the
// same source-provided call, with no builtin re-declared beside it.

export function firstDay(year: number): number {
  return new Date(Date.UTC(year, 0, 1)).getUTCDay();
}
