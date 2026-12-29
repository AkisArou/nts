// The control for `a-for-await-left-early`: the same loops with no `await`, over
// a synchronous generator, run to its end or left where there is nothing to
// clean up.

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

function* plain(): Generator<string, void, undefined> {
  yield "a";
  yield "b";
}

export function toTheEnd(n: number): Promise<string> {
  return traced(async () => {
    for (const each of plain()) log.push(each + (n & 1));
  });
}

export function broken(n: number): Promise<string> {
  return traced(async () => {
    for (const each of plain()) {
      log.push(each + (n & 1));
      break;
    }
  });
}

function firstOf(steps: Generator<string, void, undefined>): string {
  for (const each of steps) return each;
  return "none";
}

export function returnedFrom(n: number): Promise<string> {
  return traced(async () => {
    log.push(firstOf(plain()) + (n & 1));
  });
}
