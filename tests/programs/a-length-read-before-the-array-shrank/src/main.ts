// A length bounds an index only until the array gets shorter. Each loop here
// is guarded by a length read before it, and never reads past the end, so what
// a removed check would hide is asked of the compiler itself:
// `compiler/core/tests/bounds_checks.rs` counts the checks each keeps.

let log = 0;

function take(xs: number[]): void {
  xs.pop();
}

function note(value: number): void {
  log = log + value;
}

// The array shrinks inside the loop: the check stays.
export function whileItShrinks(a: number, b: number): number {
  const xs = [a, b, a + b, a - b];
  const n = xs.length;
  let total = 0;
  for (let i = 0; i < n; i++) {
    if (i === 2) break;
    total += xs[i];
    xs.pop();
  }
  return total * 10 + xs.length;
}

// A function it calls makes it shorter: the check stays.
export function whileACallShrinksIt(xs: number[]): number {
  const n = xs.length;
  let total = 0;
  for (let i = 0; i < n; i++) {
    if (i * 2 >= n) break;
    total += xs[i];
    take(xs);
  }
  return total * 10 + xs.length;
}

// The length is read after the array shrank, and nothing shrinks it again.
export function afterItShrank(xs: number[]): number {
  xs.pop();
  const n = xs.length;
  let total = 0;
  for (let i = 0; i < n; i++) total += xs[i];
  return total * 10 + xs.length;
}

// What runs inside the loop shortens nothing.
export function whileAnotherCallRuns(xs: number[]): number {
  const n = xs.length;
  let total = 0;
  for (let i = 0; i < n; i++) {
    total += xs[i];
    note(xs[i]);
  }
  return total * 10 + xs.length;
}

// Each turn of the outer loop reads the length again.
export function readAgainEachTurn(xs: number[]): number {
  let total = 0;
  while (xs.length > 0) {
    const n = xs.length;
    for (let i = 0; i < n; i++) total += xs[i];
    xs.pop();
  }
  return total;
}

export function all(a: number, b: number): string {
  const xs = (): number[] => [a, b, a + b, a - b];
  return `${whileACallShrinksIt(xs())} ${afterItShrank(xs())} ${whileAnotherCallRuns(xs())} ${readAgainEachTurn(xs())}`;
}
