// A `split` result is an array of strings, and a string holds no reference, so
// the array can never be in a cycle (#1461). It carries the descriptor a
// `string[]` the compiler makes gets (`Cycles::array`), and releasing it above
// zero offers nothing to the cycle collector.
//
// Both separators are measured: a non-empty one cuts at each match, and the
// empty one cuts between code units, through a second allocation path.
//
// Each call to replace releases the holder's array while the caller still owns
// it. Both calls used to buffer one candidate apiece. The cyclic Knot[] control
// goes through the same releases and still buffers candidates.

class Holder {
  items: string[];
  constructor(items: string[]) {
    this.items = items;
  }
}

let kept: Holder | null = null;

function replace(items: string[]): number {
  kept = new Holder(items);
  kept.items = [];
  const answer = items.length + kept.items.length;
  kept = null;
  return answer;
}

export function work(n: number): number {
  const text = n > 0 ? "a,b,c" : "x";
  const byComma = text.split(",");
  const byUnit = text.split("");
  return replace(byComma) + replace(byUnit);
}
