// The control of `a-handled-rejection-leaves-before-the-drain-ends`: the same
// loop with each promise fulfilled, which nothing notes and nothing holds past
// its turn.

let caught = 0;

async function turned(turn: number): Promise<number> {
  if (turn < 0) {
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
