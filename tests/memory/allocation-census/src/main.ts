class Link {
  readonly value: number;
  next: Link | null;

  constructor(value: number, next: Link | null) {
    this.value = value;
    this.next = next;
  }
}

function chain(length: number): Link | null {
  let head: Link | null = null;
  for (let i = 0; i < length; i++) {
    head = new Link(i, head);
  }
  return head;
}

function total(head: Link | null): number {
  let sum = 0;
  for (let at = head; at !== null; at = at.next) {
    sum += at.value;
  }
  return sum;
}

let held: Link | null = null;

export function work(_seed: number): number {
  const sum = total(chain(7));
  held = new Link(8, null);
  const control = held.value;
  held = null;
  return sum + control;
}

export const seed = 0;
