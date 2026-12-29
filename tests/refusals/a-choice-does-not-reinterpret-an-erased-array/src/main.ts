// expect: the two hold different widths
// A genuinely erased array arm must retain its width refusal. A destination
// can type a bare allocation, but cannot change the storage of an existing
// any[] variable. (A `number[]` one can be seen as erased:
// tests/programs/a-choice-between-a-number-array-and-an-erased-one.) The control changes only the arm's declared element type.
class Holder {
  storage: string[];
  constructor(choose: boolean, erased: any[]) {
    this.storage = choose ? erased : new Array(2);
  }
}

class TypedHolder {
  storage: string[];
  constructor(choose: boolean, typed: string[]) {
    this.storage = choose ? typed : new Array(2);
  }
}

export function erased(n: number, values: any[]): number {
  const h = new Holder(n < 0, values);
  h.storage[0] = `${n}`;
  return h.storage[0].length;
}

export function typedControl(n: number): number {
  const h = new TypedHolder(n < 0, [""]);
  h.storage[0] = `${n}`;
  return h.storage[0].length;
}
