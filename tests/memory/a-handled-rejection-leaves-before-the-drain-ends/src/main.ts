// A rejection that is handled at once is let go of while the drain still runs.
//
// The loop catches a rejected `await` each turn, and the whole of it is one
// drain of the microtask queue. Each promise is rejected before the `await`
// reaches it, so the runtime notes it as one that nobody may be listening to,
// to be reported when the drain ends. A note that stayed until then kept all
// thousand promises and their errors alive at once, which no other count shows:
// each is released in the end.
//
// The control, `a-handled-rejection-leaves-before-the-drain-ends-control`, is
// the same loop with the promise fulfilled.

let caught = 0;

async function turned(turn: number): Promise<number> {
  if (turn >= 0) {
    throw new Error("heard");
  }
  return turn;
}

async function turns(count: number): Promise<void> {
  for (let turn = 0; turn < count; turn++) {
    try {
      await turned(turn);
    } catch {
      caught = caught + 1;
    }
  }
}

export function work(n: number): number {
  turns(n * 1000);
  return caught;
}
