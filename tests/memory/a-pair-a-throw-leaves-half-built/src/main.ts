class Link {
  parent: Link | null = null;
  child: Link | null = null;
  value: number;
  constructor(value: number) { this.value = value; }
}

const slots: Link[] = [];

function build(n: number): void {
  const parent = new Link(n);
  const child = new Link(n + 1);
  slots[0] = parent;
  parent.child = child;
  if (n > 0) throw new Error("between the stores");
  child.parent = parent;
}

export function work(n: number): number {
  let total = 0;
  for (let i = 1; i < 4; i++) {
    try {
      build(n * i);
    } catch {
      total += 100;
    }
    total += slots[0].child!.value;
  }
  slots.length = 0;
  return total;
}
