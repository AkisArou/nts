// expect: console inspection of an erased Map entry without its managed layout

export function probe(n: number): number {
  console.log(new Map<string, any>([["key", { n: 1 }]]));
  return n;
}

export function control(n: number): number {
  console.log(new Map<string, { n: number }>([["key", { n: 1 }]]));
  return n;
}
