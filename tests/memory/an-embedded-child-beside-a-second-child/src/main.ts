class Child {
  value: number;
  constructor(value: number) { this.value = value; }
}

class Owner {
  value: number;
  child: Child | null = null;
  other: Child | null = null;
  constructor(value: number) { this.value = value; }
}

export function work(n: number): number {
  const ring: Owner[] = [];
  let total = 0;
  for (let i = 0; i < 3; i++) {
    const parent = new Owner(n + i);
    const child = new Child(n + i + 1);
    parent.child = child;
    const other = new Child(n + i + 2);
    parent.other = other;
    if (i === 0) ring.push(parent);
    else ring[0] = parent;
    total += ring[0].child!.value + ring[0].other!.value;
  }
  return total;
}
