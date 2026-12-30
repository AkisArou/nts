class Link {
  parent: Link | null = null;
  child: Link | null = null;
  value: number;
  constructor(value: number) { this.value = value; }
}

function pair(n: number): Link {
  const parent = new Link(n);
  const child = new Link(n + 1);
  parent.child = child;
  child.parent = parent;
  return parent;
}

function* steps(n: number): Generator<number, void, unknown> {
  const parent = pair(n);
  const child = parent.child!;
  yield child.value;
  yield child.parent!.value;
}

export function work(n: number): number {
  let total = 0;
  for (const value of steps(n)) total += value + pair(n + 50).value;
  return total;
}
