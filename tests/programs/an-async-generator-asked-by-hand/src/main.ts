// An async generator held as a value and asked by hand: `next()`, `return()`
// and `throw()` each answer a promise of their own, requests made while one is
// being served wait their turn, and every trace here records which microtask
// each step runs in. The control, `an-async-generator-asked-by-hand-control`,
// is the same program without the `async`: a synchronous generator, asked the
// same way.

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

async function* counted(limit: number): AsyncGenerator<number, void, unknown> {
  try {
    log.push("begins");
    for (let i = 1; i <= limit; i++) {
      yield i;
      log.push("past " + i);
    }
  } finally {
    log.push("finally");
  }
}

function tell(result: IteratorResult<number, void>): void {
  log.push(result.done ? "done" : "value " + result.value);
}

export function oneAtATime(n: number): Promise<string> {
  return traced(async () => {
    const steps = counted(n & 1);
    tell(await steps.next());
    tell(await steps.next());
    tell(await steps.next());
  });
}

/** Four requests before the first is answered. */
export function piledUp(n: number): Promise<string> {
  return traced(async () => {
    const steps = counted(2 + (n & 1));
    const first = steps.next();
    const second = steps.next();
    const third = steps.next();
    const fourth = steps.next();
    log.push("asked");
    tell(await first);
    tell(await second);
    tell(await third);
    tell(await fourth);
  });
}

export function withCallbacks(n: number): Promise<string> {
  return traced(async () => {
    const steps = counted(n & 1);
    steps.next().then(tell);
    steps.next().then(tell);
  });
}

export function returned(n: number): Promise<string> {
  return traced(async () => {
    const steps = counted(3);
    if ((n & 1) === 0) tell(await steps.next());
    log.push("closed " + (await steps.return(undefined)).done);
    tell(await steps.next());
  });
}

export function thrown(n: number): Promise<string> {
  return traced(async () => {
    const steps = counted(3);
    if ((n & 1) === 0) tell(await steps.next());
    try {
      await steps.throw(new Error("in"));
    } catch {
      log.push("caught");
    }
    tell(await steps.next());
  });
}

/** Closing requests waiting among the others. */
export function mixed(n: number): Promise<string> {
  return traced(async () => {
    const steps = counted(3 + (n & 1));
    const first = steps.next();
    const closing = steps.return(undefined);
    const after = steps.next();
    const again = steps.return(undefined);
    tell(await first);
    log.push("closed " + (await closing).done);
    tell(await after);
    log.push("closed " + (await again).done);
  });
}

/** What a request sends is the value of the `yield` it resumes. */
async function* echoes(): AsyncGenerator<number, void, string> {
  const first = yield 1;
  log.push("sent " + first);
  const second = yield Promise.resolve(2);
  log.push("sent " + second);
}

export function sentValues(n: number): Promise<string> {
  return traced(async () => {
    const steps = echoes();
    tell(await steps.next("unread"));
    tell(await steps.next("a" + (n & 1)));
    tell(await steps.next("b"));
  });
}

async function* resists(): AsyncGenerator<number, void, unknown> {
  try {
    yield 1;
  } catch {
    log.push("inner catch");
    yield 2;
  } finally {
    yield 9;
    log.push("cleaned");
  }
}

/** A `finally` that yields answers the close with an element. */
export function resisting(n: number): Promise<string> {
  return traced(async () => {
    const steps = resists();
    tell(await steps.next());
    if ((n & 1) === 0) tell(await steps.throw(new Error("in")));
    tell(await steps.return(undefined));
    tell(await steps.next());
  });
}

async function* fails(late: boolean): AsyncGenerator<number, void, unknown> {
  if (late) yield 1;
  throw new RangeError("out");
}

/** A throw rejects the request being served and finishes the rest. */
export function failing(n: number): Promise<string> {
  return traced(async () => {
    const steps = fails((n & 1) === 0);
    const asked = [steps.next(), steps.next(), steps.next()];
    for (const one of asked) {
      try {
        tell(await one);
      } catch (error) {
        log.push(error instanceof RangeError ? "range" : "other");
      }
    }
  });
}

async function* rejecting(): AsyncGenerator<number, void, unknown> {
  try {
    yield Promise.reject<number>(new Error("in"));
  } catch {
    log.push("inner catch");
    yield 5;
  }
}

/** `yield` awaits its operand, so a rejection is thrown where it stands. */
export function yieldsARejection(n: number): Promise<string> {
  return traced(async () => {
    const steps = rejecting();
    tell(await steps.next());
    tell(await steps.next());
    log.push(String(n & 1));
  });
}

class Source {
  base: number;
  constructor(base: number) {
    this.base = base;
  }
  async *each(): AsyncGenerator<number, void, unknown> {
    yield this.base;
    yield this.base + 1;
  }
}

/** Handed to a function that walks it and then asks it once more. */
async function walkAndAsk(steps: AsyncGenerator<number, void, unknown>): Promise<void> {
  for await (const value of steps) {
    log.push("walked " + value);
    break;
  }
  tell(await steps.next());
}

export function escaping(n: number): Promise<string> {
  return traced(() => walkAndAsk(new Source(n & 3).each()));
}
