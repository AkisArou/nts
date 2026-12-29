// The control for `an-async-generator-a-host-can-hand-in`: `walk` is not exported, so
// nothing can hand it a generator but this file, and it steps one directly.

// expect-ir: all: count call.virtual in walk__resume >= 1

async function* counted(count: number): AsyncGenerator<number> {
  for (let i = 1; i <= count; i++) yield i;
}

async function walk(from: AsyncGenerator<number>): Promise<number> {
  let total = 0;
  for await (const element of from) total += element;
  return total;
}

export function total(n: number): Promise<number> {
  return walk(counted(1 + (n & 7)));
}
