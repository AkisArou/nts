// expect: NTS1001 an array of Float { bits: 64 } where an array of Erased is wanted, whose slots are not this program's to choose: `Counter#constructor` is exported, and its caller chooses
//
// A host that made a `Counter` reads its field: an addon publishes `items` as
// an array of numbers. The control is a class the program keeps to itself
// (`Series` in `tests/programs/a-number-array-seen-as-unknown`).
export class Counter {
  items: number[];
  constructor(first: number) {
    this.items = [first, 2];
  }
}

const own = new Counter(1);

export function touched(): number {
  const wide: unknown[] = own.items;
  wide[0] = "written";
  return wide.length;
}
