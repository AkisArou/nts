// expect: a `return` call through an interface in a program with generators
//
// `Iterator<number>` holds a started generator and a user's iterator. A generator's frame is
// stepped and closed at the generator's own slot and fills none of the interface's, so the
// call through the interface found no entry for it: `held.generator.return?.(0)` skipped the
// generator's `finally`, and this printed `c;` where node prints `g;c;`. Refused by name until
// the interface's slots have one calling convention a frame adapts to.
//
// The control, `tests/programs/a-user-iterator-closed-through-its-interface`, has no generator,
// so the interface's dispatch reaches the class.

let log = "";

function* counting(): Generator<number> {
  try {
    yield 1;
    yield 2;
  } finally {
    log += "g;";
  }
}

class Countdown implements Iterator<number> {
  left = 2;
  next(): IteratorResult<number> {
    this.left -= 1;
    return this.left >= 0 ? { value: this.left, done: false } : { value: 0, done: true };
  }
  return(): IteratorResult<number> {
    log += "c;";
    this.left = 0;
    return { value: 0, done: true };
  }
}

class Holder {
  generator: Iterator<number>;
  user: Iterator<number>;
  constructor(generator: Iterator<number>, user: Iterator<number>) {
    this.generator = generator;
    this.user = user;
  }
}

export function closedThroughTheInterface(n: number): string {
  log = "";
  const started = counting();
  const first = started.next();
  const held = new Holder(started, new Countdown());
  held.generator.return?.(0);
  held.user.return?.(0);
  return `${n + (first.done ? 100 : first.value)} ${log}`;
}
