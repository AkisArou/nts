// `for await` over a synchronous sequence awaits every element, and the end:
// each trace records which microtask each step runs in. The control,
// `a-for-await-over-a-synchronous-sequence-control`, is the same loops without
// the `await`, which run to their end before other work has a turn.

const log: string[] = [];

/** Other work, one mark per microtask it is given. */
async function ticks(count: number): Promise<void> {
  for (let i = 1; i <= count; i++) {
    await 0;
    log.push("t" + i);
  }
}

/** What `work` does, and which of its steps other work ran between. */
async function traced(work: () => Promise<void>): Promise<string> {
  log.length = 0;
  const others = ticks(14);
  await work();
  log.push("end");
  await others;
  return log.join(" ");
}

class Countdown implements Iterable<number>, Iterator<number> {
  left: number;
  constructor(left: number) {
    this.left = left;
  }
  [Symbol.iterator](): Countdown {
    return this;
  }
  next(): IteratorResult<number> {
    return this.left > 0 ? { value: this.left--, done: false } : { value: 0, done: true };
  }
}

class Closing implements Iterable<number>, Iterator<number> {
  left: number;
  constructor(left: number) {
    this.left = left;
  }
  [Symbol.iterator](): Closing {
    return this;
  }
  next(): IteratorResult<number> {
    return this.left > 0 ? { value: this.left--, done: false } : { value: 0, done: true };
  }
  return(): IteratorResult<number> {
    log.push("returned");
    return { value: 0, done: true };
  }
}

function* counted(): Generator<number, void, unknown> {
  yield 1;
  yield 2;
}

export function overAnArray(n: number): Promise<string> {
  return traced(async () => {
    let total = 0;
    for await (const each of [1, 2, 3]) {
      if (each === (n & 3)) continue;
      total += each;
      log.push("at " + each);
    }
    log.push("total " + total);
  });
}

export function overNothing(n: number): Promise<string> {
  return traced(async () => {
    const none: number[] = [];
    for await (const each of none) log.push("at " + each + n);
  });
}

export function overText(n: number): Promise<string> {
  return traced(async () => {
    for await (const each of "ab" + (n & 1)) log.push(each);
  });
}

export function overTables(n: number): Promise<string> {
  return traced(async () => {
    for await (const [key, value] of new Map([["a", n & 3]])) log.push(key + value);
    for await (const value of new Set([4, 5])) log.push("at " + value);
  });
}

export function overAGenerator(n: number): Promise<string> {
  return traced(async () => {
    for await (const each of counted()) log.push("at " + (each + (n & 1)));
  });
}

export function overAnIterator(n: number): Promise<string> {
  return traced(async () => {
    for await (const each of new Countdown(n & 3)) log.push("at " + each);
  });
}

export function leftEarly(n: number): Promise<string> {
  return traced(async () => {
    for await (const each of [1, 2]) {
      log.push("at " + each);
      break;
    }
    log.push("out");
    for await (const each of new Countdown(2)) {
      log.push("at " + each);
      break;
    }
    log.push("out");
    for await (const each of new Closing(2 + (n & 1))) {
      log.push("at " + each);
      break;
    }
  });
}

export function thrownOut(n: number): Promise<string> {
  return traced(async () => {
    try {
      for await (const each of new Closing(3)) {
        log.push("at " + each);
        if (each !== (n & 1)) throw new Error("out");
      }
    } catch {
      log.push("caught");
    }
  });
}

/** An element that is a promise is the value it settles with. */
export function overPromises(n: number): Promise<string> {
  return traced(async () => {
    for await (const each of [Promise.resolve(n & 3), Promise.resolve(7)]) log.push("at " + each);
    const either: (number | Promise<number>)[] = [Promise.resolve(1), 2];
    for await (const each of either) log.push("at " + each);
  });
}

function* rejecting(): Generator<Promise<number>, void, unknown> {
  try {
    yield Promise.resolve(1);
    yield Promise.reject<number>(new Error("in"));
  } finally {
    log.push("finally");
  }
}

/** A rejected element closes the sequence and is thrown out of the loop. */
export function overARejection(n: number): Promise<string> {
  return traced(async () => {
    try {
      for await (const each of rejecting()) log.push("at " + (each + (n & 1)));
    } catch {
      log.push("caught");
    }
  });
}

// A completed result has its own value, whose type differs from a yielded one.
class Completing implements Iterable<number | Promise<string>>, Iterator<number | Promise<string>, Promise<string>> {
  left: number;
  finishOnClose: boolean;
  constructor(left: number, finishOnClose: boolean) {
    this.left = left;
    this.finishOnClose = finishOnClose;
  }
  [Symbol.iterator](): Completing {
    return this;
  }
  next(): IteratorResult<number | Promise<string>, Promise<string>> {
    if (this.left-- > 0) return { value: 1, done: false };
    const finished = this.finish();
    log.push(Object.keys(finished).join(","));
    return finished;
  }
  finish(): IteratorResult<number | Promise<string>, Promise<string>> {
    const done = true;
    return { done, value: Promise.reject<string>("done result") };
  }
  return(): IteratorResult<number | Promise<string>, Promise<string>> {
    log.push("return called");
    if (this.finishOnClose) return { value: Promise.reject<string>("close result"), done: (true) };
    return { value: Promise.reject<string>("unfinished close result"), done: false };
  }
}

export function awaitTheFinishedResult(n: number): Promise<string> {
  return traced(async () => {
    try {
      for await (const each of new Completing(n & 1, true)) log.push("at " + each);
      log.push("completed");
    } catch (e) {
      log.push("caught " + String(e));
    }
  });
}

export function awaitTheReturnResult(n: number): Promise<string> {
  return traced(async () => {
    try {
      for await (const each of new Completing(1, (n & 1) === 0)) {
        log.push("at " + each);
        if ((n & 2) !== 0) throw new Error("body threw");
        break;
      }
      log.push("completed");
    } catch (e) {
      log.push("caught " + String(e));
    }
  });
}

// A getter can supply a callable `return`. Both result arms hold promises.
class ClosingThroughGetter implements Iterable<Promise<number>> {
  [Symbol.iterator](): ClosingThroughGetter {
    return this;
  }
  next(): IteratorResult<Promise<number>, Promise<number>> {
    return { done: false, value: Promise.resolve(1) };
  }
  get return(): () => IteratorResult<Promise<number>, Promise<number>> {
    log.push("read return");
    return () => {
      log.push("called return");
      return { done: true, value: Promise.reject<number>("getter close result") };
    };
  }
}

export function awaitTheGetterResult(n: number): Promise<string> {
  return traced(async () => {
    try {
      for await (const each of new ClosingThroughGetter()) {
        log.push("at " + (each + (n & 1)));
        break;
      }
      log.push("completed");
    } catch (e) {
      log.push("caught " + String(e));
    }
  });
}

class ClosingThroughAny implements Iterable<number>, Iterator<number> {
  reject: boolean;
  constructor(reject: boolean) { this.reject = reject; }
  [Symbol.iterator](): ClosingThroughAny { return this; }
  next(): IteratorResult<number> { return { done: false, value: 1 }; }
  return(): any {
    const value = this.reject ? Promise.reject<number>("erased close result") : Promise.resolve(2);
    return { done: true, value };
  }
}

export function awaitTheErasedReturn(n: number): Promise<string> {
  return traced(async () => {
    try {
      for await (const each of new ClosingThroughAny((n & 1) === 0)) {
        log.push("at " + each);
        break;
      }
      log.push("completed");
    } catch (e) {
      log.push("caught " + String(e));
    }
  });
}
