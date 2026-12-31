// expect: the anonymous `{ value, enumerable }` where `Cell` is wanted
//
// The arm of a conditional builds the inner literal at its own type, whose
// `value` is a number, and the record reads its entries back as `Cell`, whose
// `value` may be absent. Stored without a word, `enumerable` was read from the
// wrong slot. `tests/programs/a-record-value-kept-at-the-record-s-layout`
// holds the same values where they are built at `Cell`'s layout.

interface Cell {
  value: number | undefined;
  enumerable: boolean;
}

interface Holder {
  text: Record<string, Cell>;
}

function make(empty: boolean): Holder {
  return empty ? { text: {} } : { text: { tail: { value: 11, enumerable: true } } };
}

export function read(n: number): boolean {
  return make(n > 5).text["tail"]!.enumerable;
}
