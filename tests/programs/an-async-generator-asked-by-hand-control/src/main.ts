// The control for `an-async-generator-asked-by-hand`: the same generator with no
// `async`, asked the same way. Nothing here waits, so every trace runs to its
// end before other work has a turn.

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

function* counted(limit: number): Generator<number, void, unknown> {
  log.push("begins");
  for (let i = 1; i <= limit; i++) {
    yield i;
    log.push("past " + i);
  }
}

function tell(result: IteratorResult<number, void>): void {
  log.push(result.done ? "done" : "value " + result.value);
}

export function oneAtATime(n: number): Promise<string> {
  return traced(async () => {
    const steps = counted(n & 1);
    tell(steps.next());
    tell(steps.next());
    tell(steps.next());
  });
}

export function piledUp(n: number): Promise<string> {
  return traced(async () => {
    const steps = counted(2 + (n & 1));
    const first = steps.next();
    const second = steps.next();
    const third = steps.next();
    const fourth = steps.next();
    log.push("asked");
    tell(first);
    tell(second);
    tell(third);
    tell(fourth);
  });
}
