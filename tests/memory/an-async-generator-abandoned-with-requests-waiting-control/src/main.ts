// The control for `an-async-generator-abandoned-with-requests-waiting`: the
// promise the generator awaits settles, so every request is answered.

let total = 0;

/** A promise that settles at once: `total` never falls below zero. */
function gate(): Promise<number> {
  return new Promise<number>((resolve) => {
    if (total >= 0) {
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
