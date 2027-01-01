// expect: construction of `Float16Array` without its typed-array storage kind

export function probe(n: number): number {
  console.log(new Float16Array(1));
  return n;
}

export function control(n: number): number {
  console.log(new Uint8Array(1));
  return n;
}
