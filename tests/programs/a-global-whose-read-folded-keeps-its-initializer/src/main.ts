// A global whose only read a fold answers -- a `number` is never `undefined`
// -- is written for nothing, and its store goes; its initializer still runs,
// so `calls` counts it. The control reads `sink`.
let calls = 0;

function count(n: number): number {
  calls++;
  return n * 2;
}

let sink = count(3);

export function probe(n: number): number {
  return sink === undefined ? -1 : calls + n;
}

console.log(probe(1));
