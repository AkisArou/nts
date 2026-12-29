// A user's iterator held as `Iterator<number>` is closed through the interface: `return?.()`
// reaches the class's own `return`. With no generator in the program, nothing else can be the
// receiver. The refusal `a-generator-and-a-user-iterator-held-as-iterators` adds a generator
// held the same way.

let log = "";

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
  user: Iterator<number>;
  constructor(user: Iterator<number>) {
    this.user = user;
  }
}

function stepOf(result: IteratorResult<number>): number {
  return result.done ? 100 : result.value;
}

/** Step the class directly, close it through the interface, step it again. */
export function closedThroughTheInterface(n: number): string {
  log = "";
  const countdown = new Countdown();
  const held = new Holder(countdown);
  let sum = n + stepOf(countdown.next());
  held.user.return?.(0);
  sum += stepOf(countdown.next());
  return `${sum} ${log}`;
}
