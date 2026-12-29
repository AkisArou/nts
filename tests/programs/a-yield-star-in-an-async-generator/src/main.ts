// `yield*` in an async generator. Over another async generator every request --
// `next()`, `return()`, `throw()` -- goes on to that one until it finishes; over
// a synchronous sequence each element is awaited as `for await` awaits it. Every
// trace records which microtask each step runs in. The control,
// `a-yield-star-in-an-async-generator-control`, is the same generators with no
// `async`.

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

async function* letters(): AsyncGenerator<string, void, undefined> {
  try {
    yield "a";
    yield "b";
  } finally {
    log.push("letters done");
  }
}

async function* words(): AsyncGenerator<string, void, undefined> {
  yield* letters();
  log.push("between");
  yield* ["c", "d"];
}

/** Only ever walked, so neither generator keeps a queue. */
export function walked(n: number): Promise<string> {
  return traced(async () => {
    for await (const each of words()) {
      log.push(each);
      if ((n & 1) === 1 && each === "a") break;
      if ((n & 2) === 2 && each === "c") break;
    }
  });
}

type Numbers = AsyncGenerator<number, void, unknown>;

async function* inner(): Numbers {
  try {
    yield 1;
    yield 2;
  } catch {
    log.push("inner catch");
    yield 7;
  } finally {
    log.push("inner finally");
  }
}

async function* outer(): Numbers {
  try {
    yield* inner();
    log.push("after");
  } finally {
    log.push("outer finally");
  }
}

function tell(result: IteratorResult<number, void>): void {
  log.push(result.done ? "done" : "value " + result.value);
}

export function stepped(n: number): Promise<string> {
  return traced(async () => {
    const steps = outer();
    tell(await steps.next());
    tell(await steps.next());
    if ((n & 1) === 0) tell(await steps.next());
    tell(await steps.next());
  });
}

export function piledUp(n: number): Promise<string> {
  return traced(async () => {
    const steps = outer();
    const first = steps.next();
    const second = steps.next();
    const third = steps.next();
    tell(await first);
    tell(await second);
    tell(await third);
    log.push(String(n & 1));
  });
}

export function returned(n: number): Promise<string> {
  return traced(async () => {
    const steps = outer();
    if ((n & 1) === 0) tell(await steps.next());
    tell(await steps.return(undefined));
    tell(await steps.next());
  });
}

export function thrown(n: number): Promise<string> {
  return traced(async () => {
    const steps = outer();
    tell(await steps.next());
    tell(await steps.throw(new Error("in")));
    if ((n & 1) === 0) tell(await steps.next());
    tell(await steps.return(undefined));
  });
}

async function* overAnArray(): Numbers {
  yield* [1, 2];
  yield* [Promise.resolve(3)];
}

export function fromAnArray(n: number): Promise<string> {
  return traced(async () => {
    const steps = overAnArray();
    tell(await steps.next());
    if ((n & 1) === 0) {
      tell(await steps.return(undefined));
    } else {
      // An array's iterator has no `throw` to hand it to.
      try {
        await steps.throw(new Error("in"));
      } catch (error) {
        log.push(error instanceof TypeError ? "type error" : "other");
      }
    }
    tell(await steps.next());
  });
}

function* counted(): Generator<number, void, unknown> {
  yield 1;
  yield 2;
}

async function* overAGenerator(): AsyncGenerator<number, string, unknown> {
  yield* counted();
  return "end";
}

export function fromAGenerator(n: number): Promise<string> {
  return traced(async () => {
    const steps = overAGenerator();
    const first = await steps.next();
    log.push("done " + first.done);
    if ((n & 1) === 0) log.push("closed " + (await steps.return("early")).done);
    log.push("done " + (await steps.next()).done);
  });
}
