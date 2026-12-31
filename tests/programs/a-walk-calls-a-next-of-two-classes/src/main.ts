// **A walk through `Iterator<number>` reads the record its classes answer.**
//
// The library's interface has no body, so the function a call through it names
// is declared from a class's own `next`. That one answers a `Step`; the walk read
// an `IteratorResult<number>`, whose `done` is where a `Step` holds its `value`.
// The loop took 1 for `done` and ended, or 0 and went on for ever.
//
//   direct   the control: the walk knows the class
//   through  the walk knows an `Iterator<number>`, which either class may be
//   taken    an array pattern over it
interface Step {
  value: number;
  done: boolean;
}

class Up implements Iterator<number> {
  at = 0;
  next(): Step {
    this.at++;
    return { value: this.at, done: this.at > 3 };
  }
}

class Down implements Iterator<number> {
  at = 10;
  next(): Step {
    this.at--;
    return { value: this.at, done: this.at < 7 };
  }
}

class Direct {
  [Symbol.iterator](): Up {
    return new Up();
  }
}

class Through implements Iterable<number> {
  up: boolean;
  constructor(up: boolean) {
    this.up = up;
  }
  [Symbol.iterator](): Iterator<number> {
    return this.up ? new Up() : new Down();
  }
}

export function direct(n: number): string {
  let text = "";
  for (const value of new Direct()) text += `${value} `;
  return `${text}${n}`;
}

export function through(n: number): string {
  let text = "";
  let steps = 0;
  for (const value of new Through(n > 0)) {
    text += `${value} `;
    if (++steps > 9) break;
  }
  return `${text}${n}`;
}

export function taken(n: number): string {
  const [a, b] = new Through(n > 0);
  const [c, ...d] = new Through(n <= 0);
  return `${a} ${b} ${c} ${d.join()} ${n}`;
}
