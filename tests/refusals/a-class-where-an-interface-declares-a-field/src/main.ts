// expect: NTS1001 a class where `Labelled` is wanted -- `Labelled` holds `label`
//
// A class value is an identity: its statics are storage of the module, so a
// field read through the interface has nothing to land on. It built a program
// that read zeros, or none at all. The control `same` only compares the
// classes, and an interface without fields takes them.
interface Labelled {
  label: string;
}
interface Marked {
  mark(): number;
}

class First {
  static label = "first";
  static mark(): number {
    return 1;
  }
}
class Second {
  static label = "second";
  static mark(): number {
    return 2;
  }
}

function labelOf(from: Labelled): string {
  return from.label;
}
function equal(one: Marked, other: Marked): boolean {
  return one === other;
}

export function throughInterface(n: number): string {
  return labelOf(First) + n;
}

export function same(n: number): string {
  return `${equal(First, First)},${equal(First, Second)},${First.label},${n}`;
}
