// expect-ir: c llvm: count str.concat.parts in nested#whole == 2
// expect-ir: c llvm: count str.concat.parts in sameIteration#whole == 1

export function nested(a: string, b: string, c: string, n: number): string {
  let out = "";
  for (let i = 0; i < (n & 3); i++) {
    const prefix = a + b + c;
    for (let j = 0; j < (n & 7); j++) {
      out += prefix + a + String(j);
    }
  }
  return out;
}

export function sameIteration(a: string, b: string, c: string, n: number): string {
  let out = "";
  for (let i = 0; i < (n & 3); i++) {
    const prefix = a + b + c;
    out += prefix + a + String(i);
  }
  return out;
}
