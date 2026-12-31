// expect: NTS1001 the anonymous `{ hours }` given to a library method
//
// The method reads its argument at `DurationLike`'s layout, and the variable's
// own type has another: `hours` would be read as `days`' place.
export function subject(hours: number): number {
  const amount = { hours };
  return new Temporal.PlainTime(12).add(amount).hour;
}

// A literal in place and a variable of the declared type take that layout.
export function control(hours: number): number {
  const amount: Temporal.DurationLike = { hours };
  const time = new Temporal.PlainTime(12);
  return time.add({ hours }).hour + time.add(amount).hour;
}
