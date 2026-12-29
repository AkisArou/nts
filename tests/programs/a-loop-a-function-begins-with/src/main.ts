// A loop that stands first in a function whose every value is a parameter. On
// the JVM its head is the method's first instruction, where the entry frame is
// implicit and a branch back still needs one written: without it the class did
// not verify. `counted` is the control: its counter is a slot of its own, and
// the store that starts it stands before the loop.

class Walk {
  left: number;
  seen = 0;
  constructor(left: number) {
    this.left = left;
  }
  step(): boolean {
    this.left--;
    this.seen = this.seen * 10 + 1;
    return this.left > 0;
  }
}

function whileFirst(walk: Walk): void {
  while (walk.step()) {}
}

function doFirst(walk: Walk): void {
  do {} while (walk.step());
}

function countedFirst(walk: Walk): void {
  for (let i = 0; i < 2 && walk.step(); i++) {}
}

export function untilDone(n: number): number {
  const walk = new Walk(n & 3);
  whileFirst(walk);
  walk.left = 2;
  doFirst(walk);
  return walk.seen;
}

export function counted(n: number): number {
  const walk = new Walk(n & 3);
  countedFirst(walk);
  return walk.seen;
}
