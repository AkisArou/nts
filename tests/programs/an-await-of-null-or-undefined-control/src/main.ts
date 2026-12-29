// The control of `an-await-of-null-or-undefined`: the same waits, each of a
// number.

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
  const others = ticks(12);
  await work();
  log.push("end");
  await others;
  return log.join(" ");
}

export function twice(n: number): Promise<string> {
  return traced(async () => {
    log.push("begins");
    await 0;
    log.push("one");
    await 0;
    log.push("two " + (n & 3));
  });
}

/** Inside a `try`, whose handler has nothing to catch. */
export function guarded(n: number): Promise<string> {
  return traced(async () => {
    try {
      for (let i = 0; i < (n & 3); i++) {
        await 0;
        log.push("past " + i);
      }
    } catch {
      log.push("caught");
    } finally {
      await 0;
      log.push("finally");
    }
  });
}

async function* spaced(limit: number): AsyncGenerator<number> {
  for (let i = 0; i < limit; i++) {
    await 0;
    yield i;
  }
}

export function inAGenerator(n: number): Promise<string> {
  return traced(async () => {
    for await (const value of spaced(1 + (n & 1))) log.push("value " + value);
  });
}
