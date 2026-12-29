// A `yield` of a value that may be a promise of one: the promise is awaited, and
// what is not one waits its microtask. The control,
// `a-yield-of-a-value-or-its-promise-control`, yields a promise every time.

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

/** Settles two microtasks after it is asked. */
async function later(value: number): Promise<number> {
  await 0;
  await 0;
  return value;
}

function either(value: number): number | Promise<number> {
  return value % 2 === 0 ? value : later(value);
}

async function* mixed(from: number): AsyncGenerator<number> {
  yield either(from);
  yield either(from + 1);
  yield either(from + 2);
}

export function walked(n: number): Promise<string> {
  return traced(async () => {
    for await (const value of mixed(n & 3)) log.push("value " + value);
  });
}

export function askedByHand(n: number): Promise<string> {
  return traced(async () => {
    const steps = mixed(n & 3);
    const first = steps.next();
    const second = steps.next();
    for (const step of [await first, await second]) if (!step.done) log.push("value " + step.value);
  });
}

async function word(value: string): Promise<string> {
  await 0;
  return value;
}

async function* words(n: number): AsyncGenerator<string> {
  yield n > 0 ? "at once" : word("later");
}

export function aReference(n: number): Promise<string> {
  return traced(async () => {
    for await (const value of words(n & 1)) log.push(value);
  });
}

async function answer(value: boolean): Promise<boolean> {
  await 0;
  return value;
}

async function* answers(n: number): AsyncGenerator<boolean> {
  yield n > 0 ? true : answer(false);
  yield n > 0 ? answer(false) : true;
}

export function aBoolean(n: number): Promise<string> {
  return traced(async () => {
    for await (const value of answers(n & 1)) log.push(value ? "yes" : "no");
  });
}
