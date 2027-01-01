// expect: NTS1001 asking for an own `count` of a class held in a value
//
// `typeof Counter` may hold `Clicks`, which only inherits `count`, so the
// answer belongs to the value and nothing in it says which class it is. The
// control asks of a class by name.
class Counter {
  static count = 1;
}
class Clicks extends Counter {}

function own(from: typeof Counter): boolean {
  return Object.hasOwn(from, "count");
}

export function throughValue(n: number): string {
  return `${own(Counter)},${own(Clicks)},${n}`;
}

export function byName(n: number): string {
  return `${Object.hasOwn(Counter, "count")},${Object.hasOwn(Clicks, "count")},${n}`;
}
