// The control for `a-frame-abandoned-on-a-later-turn`: the second promise
// settles at once, so the frame runs to its end and counting frees it.

let written = 0;
let wake: ((value: number) => void) | null = null;

/** A promise that settles at once: `n` is never below zero. */
function gate(n: number): Promise<number> {
  return new Promise<number>((resolve) => {
    if (n >= 0) {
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
