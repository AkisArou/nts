// The control for `an-async-generator-abandoned-on-a-later-turn`: the second
// promise settles at once, so every request is answered and counting frees the
// generator.

let total = 0;
let wake: ((value: number) => void) | null = null;

/** A promise that settles at once: `total` never falls below zero. */
function gate(): Promise<number> {
  return new Promise<number>((resolve) => {
    if (total >= 0) {
      resolve(1);
    }
  });
}

async function* waits(): AsyncGenerator<number, void, unknown> {
  total = total + (await new Promise<number>((resolve) => {
    wake = resolve;
  }));
  total = total + (await gate());
  yield 1;
}

function tell(result: IteratorResult<number, void>): void {
  if (!result.done) {
    total = total + result.value;
  }
}

export function work(n: number): number {
  const woken = wake;
  wake = null;
  if (woken !== null) {
    woken(n);
  }
  const asked = waits();
  asked.next().then((result) => {
    tell(result);
    asked.next().then(tell);
  });
  asked.next().then(tell);
  return n;
}
