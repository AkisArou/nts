// Two classes erased to `unknown` and recovered by `instanceof`, each with an
// array as its first field: `number[]` in one, `string[]` in the other, and
// the `string[]` is grown by `length`. An erased value can come back as any
// object type, so the hole proof meets the two classes' fields by position.
// It used to join the element types of any two arrays that met, so `number`
// became holey beside `string`, and the number read took a reference's hole
// check: C refused `nts_array_hole_checked` on a `double`, and an erased
// element its `NtsValue`. Found by c-compiles on runtime/node/util (an
// `InspectColor` tuple) and 17 other runtime modules. A `number[]` is never
// a `string[]`: an array's element width is its storage.
//
// The control, an-array-of-numbers-beside-a-pushed-array-at-its-field-position,
// grows the `string[]` with `push` instead, so nothing is holey.

class Codes {
  constructor(readonly values: number[]) {}
}

class Names {
  constructor(readonly values: string[]) {}
}

function measure(x: unknown): number {
  if (x instanceof Codes) {
    return x.values[0] + x.values[1];
  }
  if (x instanceof Names) {
    x.values.length = 4;
    x.values[3] = "d";
    return x.values.length * 10 + x.values[3].length;
  }
  return 0;
}

export function readsBoth(n: number): string {
  const codes = new Codes([n, n + 1]);
  const names = new Names(["a", "b"]);
  return `${measure(codes)} ${measure(names)} ${codes.values[0] * 2}`;
}
