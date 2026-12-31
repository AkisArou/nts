// **A walk calls a `next` or a `[Symbol.iterator]` its object holds in a field.**
//
// `{ next() { i++; ... } }` captures `i`, so the literal holds a function where
// a class has a method, and `{ next: step }` holds one as it is written. A walk
// looked for a method and was refused: "`Type38#next`, which nothing in this
// program defines", or "a method `next` with no declaration in the hierarchy".
//
//   methods    the control: the same iterator written as a class
//   captured   a literal's methods that capture
//   written    `next: step`, an arrow and a `function`, with `return` beside
//   held       `[Symbol.iterator]` itself is a field
//   closes     a `return` that is absent, `undefined` or throws
//   thrown     a throw from the held `next`, in a `try` here and in a caller
//   replaced   the `next` a walk began with goes on answering
//   ordered    `{ value, done }` answered for an `IteratorResult`, whose own
//              fields stand the other way round: this one looped for ever
type Step = { value: number; done: boolean };

let trace = "";
function say(text: string): void {
  trace += `${text} `;
}
function done(n: number): string {
  const said = trace;
  trace = "";
  return `${said}${n}`;
}

class Methods {
  at = 0;
  limit: number;
  constructor(limit: number) {
    this.limit = limit;
  }
  next(): Step {
    this.at++;
    return { value: this.at, done: this.at > this.limit };
  }
  return(): Step {
    say("r");
    return { value: 0, done: true };
  }
  [Symbol.iterator](): Methods {
    return this;
  }
}

class Captured {
  limit: number;
  constructor(limit: number) {
    this.limit = limit;
  }
  [Symbol.iterator]() {
    let at = 0;
    const limit = this.limit;
    return {
      next() {
        at++;
        if (limit === 7 && at === 3) throw new Error("next");
        return { value: at, done: at > limit };
      },
      return() {
        say("r");
        return { value: limit, done: true };
      },
    };
  }
}

export function methods(n: number): string {
  let sum = 0;
  for (const x of new Methods(4)) sum += x;
  for (const x of new Methods(4)) {
    if (x === 2) break;
  }
  const from = Array.from(new Methods(3));
  const [a, ...others] = new Methods(3);
  say(`${sum} ${from.length} ${a} ${others.length}`);
  return done(n);
}

export function captured(n: number): string {
  let sum = 0;
  for (const x of new Captured(4)) sum += x;
  for (const x of new Captured(4)) {
    if (x === 2) break;
  }
  const from = Array.from(new Captured(3));
  const [a, ...others] = new Captured(3);
  const [b] = new Captured(3);
  say(`${sum} ${from.length} ${a} ${others.length} ${b}`);
  return done(n);
}

let steps = 0;
function step(): Step {
  steps++;
  return { value: steps, done: steps > 3 };
}
const written = {
  [Symbol.iterator]() {
    steps = 0;
    return {
      next: step,
      return: function (): Step {
        say("r");
        return { value: 0, done: true };
      },
    };
  },
};

export function writtenAsAValue(n: number): string {
  let sum = 0;
  for (const x of written) sum += x;
  for (const x of written) {
    sum += x;
    break;
  }
  const [a, b] = written;
  say(`${sum} ${a} ${b}`);
  return done(n);
}

const held = {
  [Symbol.iterator]: (): { next: () => Step } => {
    let at = 10;
    return { next: () => ({ value: at++, done: at > 13 }) };
  },
};

export function heldIterator(n: number): string {
  let sum = 0;
  for (const x of held) sum += x;
  const [a, b] = held;
  say(`${sum} ${a} ${b}`);
  return done(n);
}

class NoReturn {
  [Symbol.iterator]() {
    let at = 0;
    return {
      next() {
        at++;
        return { value: at, done: false };
      },
    };
  }
}
class Closing {
  close: () => Step;
  constructor(close: () => Step) {
    this.close = close;
  }
  [Symbol.iterator]() {
    let at = 0;
    return {
      next() {
        at++;
        return { value: at, done: false };
      },
      return: this.close,
    };
  }
}
class Unset {
  [Symbol.iterator](): { next: () => Step; return: (() => Step) | undefined } {
    let at = 0;
    return { next: () => ({ value: ++at, done: false }), return: undefined };
  }
}

export function closes(n: number): string {
  for (const x of new NoReturn()) {
    say(`absent ${x};`);
    break;
  }
  const [a] = new NoReturn();
  for (const x of new Unset()) {
    say(`undefined ${x};`);
    break;
  }
  const [b] = new Unset();
  const quiet = new Closing(() => {
    say("r");
    return { value: 0, done: true };
  });
  for (const x of quiet) {
    say(`${x};`);
    break;
  }
  const [c] = quiet;
  const loud = new Closing(() => {
    throw new Error("return");
  });
  try {
    for (const x of loud) {
      say(`${x}`);
      break;
    }
    say("went on;");
  } catch (error) {
    say(`caught ${(error as Error).message};`);
  }
  try {
    const [d] = loud;
    say(`${d} went on;`);
  } catch (error) {
    say(`caught ${(error as Error).message};`);
  }
  try {
    for (const x of loud) throw new Error(`body ${x}`);
  } catch (error) {
    say(`caught ${(error as Error).message};`);
  }
  say(`${a} ${b} ${c}`);
  return done(n);
}

function total(source: Captured): number {
  let sum = 0;
  for (const x of source) sum += x;
  return sum;
}

export function thrown(n: number): string {
  try {
    for (const x of new Captured(7)) say(`${x}`);
  } catch (error) {
    say(`caught ${(error as Error).message};`);
  }
  try {
    say(`${total(new Captured(7))}`);
  } catch (error) {
    say(`caught ${(error as Error).message};`);
  }
  try {
    const [a, b, c] = new Captured(7);
    say(`${a} ${b} ${c}`);
  } catch (error) {
    say(`caught ${(error as Error).message};`);
  }
  say(`${total(new Captured(2))}`);
  return done(n);
}

class Replaced {
  next: () => Step = () => ({ value: 1, done: false });
  [Symbol.iterator](): Replaced {
    return this;
  }
}

export function replaced(n: number): string {
  const source = new Replaced();
  let count = 0;
  for (const x of source) {
    source.next = () => ({ value: 2, done: false });
    say(`${x}`);
    if (++count === 3) break;
  }
  const box = { x: 0 };
  const change = (): { x: number } => {
    source.next = () => ({ value: 3, done: false });
    return box;
  };
  let a = 0;
  [a, change().x] = source;
  say(`${a} ${box.x}`);
  return done(n);
}

class Named {
  limit: number;
  constructor(limit: number) {
    this.limit = limit;
  }
  [Symbol.iterator](): Iterator<string> {
    let at = 0;
    const limit = this.limit;
    return {
      next() {
        at++;
        return { value: "x" + at, done: at > limit };
      },
      return() {
        say("r");
        return { value: "", done: true };
      },
    };
  }
}

export function ordered(n: number): string {
  let sum = "";
  for (const x of new Named(4)) sum += x;
  for (const x of new Named(4)) {
    if (x === "x2") break;
  }
  const [a, ...others] = new Named(3);
  const [b] = new Named(3);
  say(`${sum} ${a} ${others.length} ${b}`);
  return done(n);
}
