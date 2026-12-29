// The control for `a-yield-star-in-an-async-generator`: the same generators with
// no `async`, walked to their end.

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

function* letters(): Generator<string, void, undefined> {
  yield "a";
  yield "b";
}

function* words(): Generator<string, void, undefined> {
  yield* letters();
  log.push("between");
  yield* ["c", "d"];
}

export function walked(n: number): Promise<string> {
  return traced(async () => {
    for (const each of words()) log.push(each + (n & 1));
  });
}

type Numbers = Generator<number, void, unknown>;

function* inner(): Numbers {
  yield 1;
  yield 2;
}

function* outer(): Numbers {
  yield* inner();
  log.push("after");
}

function tell(result: IteratorResult<number, void>): void {
  log.push(result.done ? "done" : "value " + result.value);
}

export function stepped(n: number): Promise<string> {
  return traced(async () => {
    const steps = outer();
    tell(steps.next());
    tell(steps.next());
    if ((n & 1) === 0) tell(steps.next());
    tell(steps.next());
  });
}
