// expect: console %o of a callable without its hidden properties

function named(): number { return 1; }
class Point {}

export function probe(n: number): number {
  console.log("%o", named);
  return n;
}

export function probeClass(n: number): number {
  console.log("%o", Point);
  return n;
}

export function control(n: number): number {
  console.log("%O", named);
  console.log("%O", Point);
  return n;
}
