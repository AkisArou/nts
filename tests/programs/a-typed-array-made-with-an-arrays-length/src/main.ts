// expect-ir: all: no array.get.checked in copy
// expect-ir: all: no array.set.checked in copy
// expect-ir: all: no array.get.checked in Counted#sum
// expect-ir: all: count array.get.checked in grownBetween >= 1
// expect-ir: all: count array.get.checked in grownInTheLoop >= 1
// expect-ir: all: count array.get.checked in detachedBetween >= 1
//
// `new Float64Array(list.length)` walked while `i < list.length` reads the
// length twice, and nothing between the two resizes an array, so the second is
// the count the typed array was made with and no access needs a check.
//
// Each of the last three changes one thing, on a path the calls here do not
// take: the list grows after the count was read, before the loop or inside it,
// or the buffer moves away. Their reads keep the check.

function listed(n: number): number[] {
  const list: number[] = [];
  for (let i = 0; i < (n & 7); i++) {
    list.push(i * 3 + 1);
  }
  return list;
}

class Counted {
  readonly count: number;

  constructor(count: number) {
    this.count = count;
  }

  sum(): number {
    const items = new Uint8Array(this.count);
    let sum = 0;
    for (let i = 0; i < this.count; i++) {
      sum += items[i]! + i;
    }
    return sum;
  }
}

function copy(list: number[]): number {
  const items = new Float64Array(list.length);
  let sum = 0;
  for (let i = 0; i < list.length; i++) {
    items[i] = list[i]!;
    sum += items[i]! * 2;
  }
  return sum;
}

export function copied(n: number): number {
  return copy(listed(n));
}

export function ofAField(n: number): number {
  return new Counted((n & 7) + 1).sum();
}

export function grownBetween(n: number): number {
  const list = listed(n);
  const items = new Int32Array(list.length);
  if (n === 1234.5) {
    list.push(1);
  }
  let sum = 0;
  for (let i = 0; i < list.length; i++) {
    sum += items[i]! + i;
  }
  return sum;
}

export function grownInTheLoop(n: number): number {
  const list = listed(n);
  const items = new Int32Array(list.length);
  let sum = 0;
  for (let i = 0; i < list.length; i++) {
    sum += items[i]! + i;
    if (sum > 1e300) {
      list.push(sum);
    }
  }
  return sum;
}

export function detachedBetween(n: number): number {
  const list = listed(n);
  const items = new Int32Array(list.length);
  if (n === 1234.5) {
    items.buffer.transfer();
  }
  let sum = 0;
  for (let i = 0; i < list.length; i++) {
    sum += items[i]! + i;
  }
  return sum;
}
