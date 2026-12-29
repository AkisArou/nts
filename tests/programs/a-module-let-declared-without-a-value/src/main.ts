// A module let without an initializer holds undefined until its first store.
// The reader admits undefined even though the checker types the read as number.

let count: number;

function readCount(): number | undefined {
  return count;
}

function setCount(): void {
  count = 1;
}

const before = readCount();
setCount();
const after = readCount();

// The control's first store is the statement after the declaration.
let settled: number;
settled = 1;

function readSettled(): number | undefined {
  return settled;
}

const control = readSettled();

export function observed(n: number): string {
  return `${before},${after},${control}:${n}`;
}
