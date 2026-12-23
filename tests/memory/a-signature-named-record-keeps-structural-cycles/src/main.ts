class Fn__Record {}

class Box {
  next: Fn__Record | null = null;
  value: number;
  constructor(n: number) { this.value = n; }
}

function identity<T>(x: T): T { return x; }

// A module owner makes the collector responsible for the published cycle.
let published: Box | null = null;

export function work(n: number): number {
  const box = new Box(n);
  box.next = identity<Fn__Record>(box);
  published = box;
  const answer = published.value;
  published = null;
  return answer;
}
