// expect: a walk of an interface whose `next()` bodies answer different records
//
// `Up` answers `{ value, done }` and `Down` `{ done, value }`. The function a call
// through `Iterator<number>` names is declared from one of them, so what the call
// answers is laid out as only that one's record is.
//
// The control, `tests/programs/a-walk-calls-a-next-of-two-classes`, has two
// classes that answer one record.
class Up implements Iterator<number> {
  at = 0;
  next() {
    this.at++;
    return { value: this.at, done: this.at > 3 };
  }
}

class Down implements Iterator<number> {
  at = 10;
  next() {
    this.at--;
    return { done: this.at < 7, value: this.at };
  }
}

class Source implements Iterable<number> {
  up: boolean;
  constructor(up: boolean) {
    this.up = up;
  }
  [Symbol.iterator](): Iterator<number> {
    return this.up ? new Up() : new Down();
  }
}

export function walked(n: number): string {
  let text = "";
  for (const value of new Source(n > 0)) text += `${value} `;
  return `${text}${n}`;
}
