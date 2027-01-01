// expect: console inspection of an erased Set entry without its managed layout

export function probe(n: number): number {
  console.log(new Set<any>([{ n: 1 }]));
  return n;
}

export function control(n: number): number {
  console.log(new Set<{ n: number }>([{ n: 1 }]));
  return n;
}
