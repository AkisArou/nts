// An `async` function abandoned on its second `await`, a turn after its first.
//
// Each call settles the promise the last call's frame waits on, so that frame
// resumes in this call's turn and suspends on a promise nobody can settle. Its
// count then goes from the queue to the new promise's reaction: the frame holds
// the promise, the promise its reaction, and the reaction the frame, with no
// count having fallen. The collector looked at the frame when the last turn
// ended, and found it waiting on a promise the program still held. So only an
// offer made by that move frees it.
//
// The control, `a-frame-abandoned-on-a-later-turn-control`, is the same program
// with the second promise settled.

let written = 0;
let wake: ((value: number) => void) | null = null;

/** A promise that never settles: `n` is never below zero. */
function gate(n: number): Promise<number> {
  return new Promise<number>((resolve) => {
    if (n < 0) {
      resolve(n);
    }
  });
}

async function waits(n: number): Promise<void> {
  written = await new Promise<number>((resolve) => {
    wake = resolve;
  });
  written = await gate(n);
}

export function work(n: number): number {
  const woken = wake;
  wake = null;
  if (woken !== null) {
    woken(n);
  }
  waits(n);
  return n;
}
