class Child {
  value: number;
  constructor(value: number) { this.value = value; }
}

class Owner {
  value: number;
  child?: Child;
  constructor(value: number) { this.value = value; }
}

export function work(n: number): number {
  const ring: Owner[] = [];
  let total = 0;
  for (let i = 0; i < 3; i++) {
    const parent = new Owner(n + i);
    const child = new Child(n + i + 1);
    parent.child = child;
    if (n < 0 && i === 1) parent.child = undefined;
    if (i === 0) ring.push(parent);
    else ring[0] = parent;
    total += (ring[0].child?.value ?? -1) + ring[0].value;
  }
  return total;
}
