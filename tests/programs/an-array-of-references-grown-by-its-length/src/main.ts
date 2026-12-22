// `a.length = n` above the length leaves holes: slots the array does not
// have, which read as `undefined`, which `forEach`, `some`, `every`, `filter`
// and a seeded `reduce` skip, and which `slice` keeps. An array of references
// marks each with a sentinel distinct from a stored `undefined`
// (docs/foundations/objects.md#holes), so every function below sees the
// hole, the stored `undefined` and the filled slots apart.
//
// A copy made by iterating (a spread, `Array.from`, a rest element, a rest
// parameter a call, a closure call or `apply` spreads into) reads each hole as `undefined`, so the copy
// holds `undefined` where `slice` would keep the hole: `aCopyReadsTheHoles`,
// with `aCopyOfThePushed` as its control.
//
// The control, `grownByPush`, writes the same slots with `push`, so it has no
// hole and agrees before and after. `appendGrowsItsStorage` is Are We Fast
// Yet's `Vector#append`, which grows its storage by `slice` and `length` and
// reads only the slots it filled: before holes existed it stopped awfy-json
// and awfy-deltablue at their first growth.

function grown(n: number): (string | undefined)[] {
  const xs: (string | undefined)[] = ["a", "b"];
  xs.length = 5 + (n & 3);
  xs[2] = undefined;
  xs[4] = "e" + n;
  return xs;
}

function spell(x: string | undefined): string {
  return x === undefined ? "u" : x;
}

export function readsEachSlot(n: number): string {
  const xs = grown(n);
  let out = "";
  for (let i = 0; i < xs.length; i++) {
    out += spell(xs[i]);
  }
  return out;
}

export function skipsTheHoles(n: number): string {
  const xs = grown(n);
  let visits = 0;
  xs.forEach((x) => {
    visits += x === undefined ? 10 : 1;
  });
  const kept = xs.filter((x) => x === undefined).length;
  const every = xs.every((x) => x !== undefined);
  const some = xs.some((x) => x === undefined);
  const joined = xs.reduce((acc, x) => acc + spell(x), "");
  return `${visits} ${kept} ${every} ${some} ${joined}`;
}

export function aSliceKeepsTheHoles(n: number): string {
  const ys = grown(n).slice(1);
  let visits = 0;
  ys.forEach((y) => {
    visits += y === undefined ? 10 : 1;
  });
  return `${ys.length} ${visits} ${spell(ys[1])} ${spell(ys[2])} ${spell(ys[3])}`;
}

export function pushAfterTheHoles(n: number): string {
  const xs = grown(n);
  xs.push("p" + n);
  let visits = 0;
  xs.forEach((x) => {
    visits += x === undefined ? 10 : 1;
  });
  return `${xs.length} ${visits} ${spell(xs[xs.length - 1])}`;
}

function gathered(...items: (string | undefined)[]): (string | undefined)[] {
  return items;
}

function gatheredAfter(
  _first: string,
  ...items: (string | undefined)[]
): (string | undefined)[] {
  return items;
}

const gatheredByAClosure = (...items: (string | undefined)[]): (string | undefined)[] => items;

function visitsOfCopies(xs: (string | undefined)[]): string {
  const counts: number[] = [];
  const spread = [...xs];
  const from = Array.from(xs);
  const [, ...rest] = xs;
  const spreadIntoRest = gathered(...xs);
  const spreadAfterAnArgument = gatheredAfter("z", ...xs);
  const spreadIntoAClosure = gatheredByAClosure(...xs);
  const applied = gathered.apply(undefined, xs);
  for (const copy of [
    spread,
    from,
    rest,
    spreadIntoRest,
    spreadAfterAnArgument,
    spreadIntoAClosure,
    applied,
  ]) {
    let visits = 0;
    copy.forEach((x) => {
      visits += x === undefined ? 10 : 1;
    });
    counts.push(visits);
  }
  return `${counts.join(",")} ${spell(spread[3])} ${spell(from[2])} ${spell(rest[2])}`;
}

export function aCopyReadsTheHoles(n: number): string {
  return visitsOfCopies(grown(n));
}

export function aCopyOfThePushed(n: number): string {
  const xs: (string | undefined)[] = ["a", "b", undefined];
  for (let i = 3; i < 5 + (n & 3); i++) {
    xs.push(undefined);
  }
  xs[4] = "e" + n;
  return visitsOfCopies(xs);
}

export function grownByPush(n: number): string {
  const xs: (string | undefined)[] = ["a", "b"];
  xs.push(undefined, undefined, "e" + n);
  let visits = 0;
  xs.forEach((x) => {
    visits += x === undefined ? 10 : 1;
  });
  let out = "";
  for (let i = 0; i < xs.length; i++) {
    out += spell(xs[i]);
  }
  return `${xs.length} ${visits} ${out}`;
}

class Item {
  constructor(readonly weight: number) {}
}

class Items {
  storage: Item[] = [new Item(0)];
  last = 0;

  append(item: Item): void {
    if (this.last >= this.storage.length) {
      const newLength = this.storage.length * 2;
      this.storage = this.storage.slice();
      this.storage.length = newLength;
    }
    this.storage[this.last] = item;
    this.last++;
  }

  sum(): number {
    let total = 0;
    for (let i = 0; i < this.last; i++) {
      total += this.storage[i].weight;
    }
    return total;
  }
}

export function appendGrowsItsStorage(n: number): number {
  const items = new Items();
  const count = 3 + (n & 15);
  for (let i = 0; i < count; i++) {
    items.append(new Item(i * 2 + 1));
  }
  return items.sum() * 100 + items.storage.length;
}
