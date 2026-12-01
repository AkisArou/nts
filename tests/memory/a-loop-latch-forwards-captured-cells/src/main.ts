// Inlining forEach leaves three frame cells carried across the loop latch.
function frameCells(values: number[]): number {
  let x = 0;
  let y = 0;
  let z = 0;
  values.forEach((value) => {
    x += value;
    y += x;
    z += y;
  });
  return x + y + z;
}

// Each reader holds the same three cells past the loop and the call.
function escapedCells(values: number[], readers: Array<() => number>): number {
  let x = 0;
  let y = 0;
  let z = 0;
  values.forEach((value) => {
    x += value;
    y += x;
    z += y;
    readers.push(() => x + y + z);
  });
  return x + y + z;
}

export function work(n: number): number {
  const values = [n, 2, 3, 4];
  const readers: Array<() => number> = [];
  let total = frameCells(values) + escapedCells(values, readers);
  for (let i = 0; i < readers.length; i++) {
    total += readers[i]();
  }
  return total;
}
