// An async generator dropped while its request waits on a promise that never
// settles, a turn after it was asked.
//
// Each call settles the promise the last call's generator waits on. Its body
// then suspends on one nobody can settle, and its frame's count goes from the
// queue to that promise's reaction. The frame, the promise and the reaction
// hold each other, with no count having fallen since the last collection, and
// the request's promise and its reactions hang on the frame. So only an offer
// made by that move frees them.
//
// The control, `an-async-generator-abandoned-on-a-later-turn-control`, is the
// same program with the second promise settled.

let total = 0;
let wake: ((value: number) => void) | null = null;

/** A promise that never settles: `total` never falls below zero. */
function gate(): Promise<number> {
  return new Promise<number>((resolve) => {
    if (total < 0) {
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
