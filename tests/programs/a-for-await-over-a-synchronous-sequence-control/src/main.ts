// The control for `a-for-await-over-a-synchronous-sequence`: the same loops
// without the `await`.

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
    for (const each of [1, 2, 3]) {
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
    for (const each of none) log.push("at " + each + n);
  });
}

export function overText(n: number): Promise<string> {
  return traced(async () => {
    for (const each of "ab" + (n & 1)) log.push(each);
  });
}

export function overTables(n: number): Promise<string> {
  return traced(async () => {
    for (const [key, value] of new Map([["a", n & 3]])) log.push(key + value);
    for (const value of new Set([4, 5])) log.push("at " + value);
  });
}

export function overAGenerator(n: number): Promise<string> {
  return traced(async () => {
    for (const each of counted()) log.push("at " + (each + (n & 1)));
  });
}

export function overAnIterator(n: number): Promise<string> {
  return traced(async () => {
    for (const each of new Countdown(n & 3)) log.push("at " + each);
  });
}

export function leftEarly(n: number): Promise<string> {
  return traced(async () => {
    for (const each of [1, 2]) {
      log.push("at " + each);
      break;
    }
    log.push("out");
    for (const each of new Countdown(2)) {
      log.push("at " + each);
      break;
    }
    log.push("out");
    for (const each of new Closing(2 + (n & 1))) {
      log.push("at " + each);
      break;
    }
  });
}

export function thrownOut(n: number): Promise<string> {
  return traced(async () => {
    try {
      for (const each of new Closing(3)) {
        log.push("at " + each);
        if (each !== (n & 1)) throw new Error("out");
      }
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
    return { done: true, value: Promise.resolve<string>("done result") };
  }
  return(): IteratorResult<number | Promise<string>, Promise<string>> {
    log.push("return called");
    if (this.finishOnClose) return { value: Promise.resolve<string>("close result"), done: true };
    return { value: Promise.resolve<string>("unfinished close result"), done: false };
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
      return { done: true, value: Promise.resolve(2) };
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
