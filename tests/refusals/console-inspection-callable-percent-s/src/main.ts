// expect: console %s of a callable without its source text

function named(): number { return 1; }
class Point {}

export function probe(n: number): number {
  console.log("%s", named);
  return n;
}

export function probeClass(n: number): number {
  console.log("%s", Point);
  return n;
}

export function control(n: number): number {
  console.log("%s", named.name);
  console.log("%s", "Point");
  return n;
}
