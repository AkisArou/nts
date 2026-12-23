class Fn__Record {}

class Box {
  next: Fn__Record | null = null;
  value: number;
  constructor(n: number) { this.value = n; }
}

function identity<T>(x: T): T { return x; }

// Publish the same Box as the cyclic fixture, with a different field value.
let published: Box | null = null;

export function work(n: number): number {
  const box = new Box(n);
  box.next = identity<Fn__Record>(new Fn__Record());
  published = box;
  const answer = published.value;
  published = null;
  return answer;
}
