// Async generators dropped while a request of theirs can never be answered.
//
// `asked` is suspended on a promise that never settles, with one request being
// served and one waiting behind it. Its frame holds the waiting request, the
// request its promise, the promise its reaction, and the reaction the closure
// that captured `asked`: a cycle through the queue, which nothing outside holds
// once `work` returns, so only the collector can free it. `dropped` is
// suspended at a `yield` with nothing asked of it, and counting frees it.
//
// The control, `an-async-generator-abandoned-with-requests-waiting-control`, is
// the same program with the awaited promise settled: every request is answered,
// each reaction runs and is dropped, and no cycle is left.

let total = 0;

/** A promise that never settles: `total` never falls below zero. */
function gate(): Promise<number> {
  return new Promise<number>((resolve) => {
    if (total < 0) {
      resolve(1);
    }
  });
}

async function* waits(): AsyncGenerator<number, void, unknown> {
  yield 1;
  total = total + (await gate());
  yield 2;
}

function tell(result: IteratorResult<number, void>): void {
  if (!result.done) {
    total = total + result.value;
  }
}

/** Three requests, the last asking for one more when it is answered. */
export function work(n: number): number {
  const asked = waits();
  asked.next().then(tell);
  asked.next().then(tell);
  asked.next().then((result) => {
    tell(result);
    asked.next().then(tell);
  });
  const dropped = waits();
  dropped.next().then(tell);
  return n;
}
