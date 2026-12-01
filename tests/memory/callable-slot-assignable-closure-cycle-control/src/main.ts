// Control for callable-slot-assignable-closure-cycle: the arrow's signature
// is exactly the field's, so the closure is related to it by its base.

class Owner {
  value: number;
  read: () => number;
  constructor(value: number) {
    this.value = value;
    this.read = (): number => this.value;
  }
}

export function work(n: number): number {
  let total = 0;
  for (let i = 0; i < 4 + n; i++) {
    const owner = new Owner(i);
    total = total + owner.read();
  }
  return total;
}
