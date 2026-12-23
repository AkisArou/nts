// The control for an-array-of-numbers-beside-a-grown-array-at-its-field-position:
// the same program, with the `string[]` grown by `push` rather than by
// `length`, so no element type is holey.

class Codes {
  constructor(readonly values: number[]) {}
}

class Names {
  constructor(readonly values: string[]) {}
}

function measure(x: unknown, grow: boolean): number {
  if (x instanceof Codes) {
    return x.values[0] + x.values[1];
  }
  if (x instanceof Names) {
    if (grow) {
      x.values.push("", "d");
    }
    return x.values.length * 10 + (grow ? x.values[3].length : x.values[1].length);
  }
  return 0;
}

export function readsBoth(n: number): string {
  const codes = new Codes([n, n + 1]);
  const names = new Names(["a", "b"]);
  return `${measure(codes, false)} ${measure(names, (n & 1) === 1)} ${codes.values[0] * 2}`;
}
