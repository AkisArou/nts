// A callable field holds an arrow whose own signature is assignable to the
// field's type but not the same one (it adds an optional parameter), so it
// is stored with no conversion and has no base relation to the field's
// signature. The arrow captures its owner, which is a cycle.

class Owner {
  value: number;
  read: () => number;
  constructor(value: number) {
    this.value = value;
    this.read = (scale: number = 1) => this.value * scale;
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
