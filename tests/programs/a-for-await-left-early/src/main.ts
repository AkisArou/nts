// A `for await` over an async generator no one else holds, left early or run to
// its end. Leaving closes the generator and waits for it: the `finally` it
// stopped inside runs, and a later walk of it finds it finished. Every trace
// records which microtask each step runs in. The control,
// `a-for-await-left-early-control`, is the same loops with no `await` and a
// synchronous generator.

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

async function* plain(): AsyncGenerator<string, void, undefined> {
  yield "a";
  yield "b";
}

async function* guarded(): AsyncGenerator<string, void, undefined> {
  try {
    yield "a";
    yield "b";
  } finally {
    log.push("finally");
    await 0;
    log.push("cleaned");
  }
}

export function toTheEnd(n: number): Promise<string> {
  return traced(async () => {
    for await (const each of (n & 1) === 0 ? plain() : guarded()) log.push(each);
  });
}

export function broken(n: number): Promise<string> {
  return traced(async () => {
    const steps = (n & 1) === 0 ? plain() : guarded();
    for await (const each of steps) {
      log.push(each);
      break;
    }
    for await (const each of steps) log.push("again " + each);
  });
}

async function firstOf(steps: AsyncGenerator<string, void, undefined>): Promise<string> {
  for await (const each of steps) return each;
  return "none";
}

export function returnedFrom(n: number): Promise<string> {
  return traced(async () => {
    log.push(await firstOf((n & 1) === 0 ? plain() : guarded()));
  });
}

export function thrownOut(n: number): Promise<string> {
  return traced(async () => {
    try {
      for await (const each of guarded()) {
        log.push(each);
        if ((n & 1) === 0 || each === "b") throw new Error("out");
      }
    } catch {
      log.push("caught");
    }
  });
}

/** Two loops deep, both closed by one labelled `break`. */
export function bothClosed(n: number): Promise<string> {
  return traced(async () => {
    outer: for await (const one of guarded()) {
      for await (const other of guarded()) {
        log.push(one + other);
        if ((n & 1) === 0) break outer;
        continue outer;
      }
    }
  });
}

/** A rejected `await` leaves the loop as a `throw` there would. */
export function rejectedInside(n: number): Promise<string> {
  return traced(async () => {
    try {
      for await (const each of guarded()) {
        log.push(each);
        await Promise.reject<number>(new Error("in " + (n & 1)));
      }
    } catch (error) {
      log.push(error instanceof Error ? error.message : "other");
    }
  });
}

async function* breaksDown(): AsyncGenerator<string, void, undefined> {
  yield "a";
  throw new RangeError("out");
}

/** Its own throw leaves it finished, so there is nothing to close. */
export function failsItself(n: number): Promise<string> {
  return traced(async () => {
    try {
      for await (const each of breaksDown()) log.push(each + (n & 1));
    } catch (error) {
      log.push(error instanceof RangeError ? "range" : "other");
    }
  });
}
