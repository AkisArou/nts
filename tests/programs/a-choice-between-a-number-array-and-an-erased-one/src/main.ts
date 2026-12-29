// A field typed `number[]` that a choice may fill with an `any[]`: the field's
// arrays hold erased elements, and a read of one is checked for a number.
// The control changes only the arm's declared element type.
class Holder {
  storage: number[];
  constructor(choose: boolean, erased: any[]) {
    this.storage = choose ? erased : new Array(2);
  }
}

class TypedHolder {
  storage: number[];
  constructor(choose: boolean, typed: number[]) {
    this.storage = choose ? typed : new Array(2);
  }
}

export function erased(n: number): number {
  const h = new Holder(n < 0, [0, "kept"]);
  h.storage[0] = n;
  return h.storage[0];
}

export function typedControl(n: number): number {
  const h = new TypedHolder(n < 0, [0]);
  h.storage[0] = n;
  return h.storage[0];
}
