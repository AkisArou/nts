// A walk inside a `try` over an iterator an object literal writes. The walk
// calls `next` through `Iterator<number>`, which a library declares and no
// class of the program writes, so its literal's body was not found and the
// walk did not test for a throw: the error left the function, past the `catch`.
//
// The control's iterator is an instance of a class the walk knows, whose `next`
// was always found.

function literal(limit: number): Iterator<number> {
  let at = 0;
  return {
    next(): IteratorResult<number> {
      if (at === limit) throw new Error("literal " + at);
      return { value: at++, done: false };
    },
  };
}

class Counter {
  private at = 0;
  private readonly limit: number;
  constructor(limit: number) {
    this.limit = limit;
  }
  next(): IteratorResult<number> {
    if (this.at === this.limit) throw new Error("class " + this.at);
    return { value: this.at++, done: false };
  }
}

class Literals implements Iterable<number> {
  private readonly limit: number;
  constructor(limit: number) {
    this.limit = limit;
  }
  [Symbol.iterator](): Iterator<number> {
    return literal(this.limit);
  }
}

class Counters {
  private readonly limit: number;
  constructor(limit: number) {
    this.limit = limit;
  }
  [Symbol.iterator](): Counter {
    return new Counter(this.limit);
  }
}

function limitOf(n: number): number {
  return n > 5 ? 5 : n > 0 ? Math.floor(n) : 0;
}

function why(error: unknown): string {
  return error instanceof Error ? error.message : "?";
}

export function caught(n: number): string {
  let sum = 0;
  try {
    for (const value of new Literals(limitOf(n))) sum += value;
    return "none";
  } catch (error) {
    return `${why(error)} after ${sum}`;
  }
}

function total(limit: number): number {
  let sum = 0;
  for (const value of new Literals(limit)) sum += value;
  return sum;
}

export function caughtByTheCaller(n: number): string {
  try {
    return String(total(limitOf(n)));
  } catch (error) {
    return why(error);
  }
}

/** `new Set` walks what it is given, and so does `Array.from`. */
export function collected(n: number): string {
  const limit = limitOf(n);
  let text = "";
  try {
    text += new Set(new Literals(limit)).size;
  } catch (error) {
    text += why(error);
  }
  try {
    text += Array.from(new Literals(limit)).length;
  } catch (error) {
    text += why(error);
  }
  return text;
}

export function control(n: number): string {
  let sum = 0;
  try {
    for (const value of new Counters(limitOf(n))) sum += value;
    return "none";
  } catch (error) {
    return `${why(error)} after ${sum}`;
  }
}
