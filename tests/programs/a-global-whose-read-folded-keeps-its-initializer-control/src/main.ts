// A global whose read stays keeps its store and its initializer's effect.
// The subject answers its only read by a fold.
let calls = 0;

function count(n: number): number {
  calls++;
  return n * 2;
}

let sink = count(3);

export function probe(n: number): number {
  return sink + calls + n;
}

console.log(probe(1));
