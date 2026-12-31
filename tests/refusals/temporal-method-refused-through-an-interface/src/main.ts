// expect: NTS1001 a parameter of unrepresentable type
//
// `toLocaleString` has no provider body yet. Reached through another interface
// it is refused as a direct call is, and no other object's method answers.
interface Localised {
  toLocaleString(): string;
}

function all(): Localised[] {
  return [
    new Temporal.PlainTime(1, 2, 3),
    {
      toLocaleString(): string {
        return "own";
      },
    },
  ];
}

export function subject(): string {
  return all()
    .map((one) => one.toLocaleString())
    .join(" ");
}

export function control(): string {
  return new Temporal.PlainTime(1, 2, 3).toString();
}
