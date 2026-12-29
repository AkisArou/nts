// A variable first given one function and later another calls the one it holds,
// where a closure captures it: the closure and the function share one cell,
// which was typed by the first function's own class, and a call through that
// class calls that function (`hir/lower/coercion.rs`, `held_as_a_function`).
// Loops and joins without a capture are here beside it
// (tests/programs/a-closure-reassigned-across-a-loop has them at length).
//
// The control never assigns again.

type Step = (x: number) => number;

export function control(n: number): number {
  let step: Step = (x) => x + 1;
  let total = 0;
  for (let i = 0; i < 3; i++) total += step(n);
  return total;
}

export function inALoop(n: number): number {
  let step: Step = (x) => x + 1;
  let total = 0;
  for (let i = 0; i < 4; i++) {
    total += step(n);
    step = (x) => x * 100;
  }
  return total;
}

export function fromAParameter(n: number): number {
  const swap = (next: Step): number => {
    let step: Step = (x) => x + 1;
    let total = 0;
    while (total < 5) {
      total += Math.abs(step(n)) + 1;
      step = next;
    }
    return total;
  };
  return swap((x) => x * 2) + swap((x) => x - 3);
}

export function captured(n: number): number {
  let step: Step = (x) => x + 1;
  const replace = (): void => {
    step = (x) => x * 10;
  };
  const before = step(n);
  replace();
  return before + step(n);
}

export function capturedByValue(n: number): number {
  let inner: Step = (k) => k + 1;
  if (n > 2) {
    inner = (k) => k + n;
  }
  const outer = (): number => inner(n);
  return outer();
}

export function release(n: number): string {
  let finish: (value: number) => void = () => {};
  let seen = 0;
  const wait = (then: (value: number) => void): void => {
    finish = then;
  };
  wait((value) => {
    seen += value;
  });
  finish(n);
  finish(1);
  return "seen " + seen;
}

export function lateInitialised(n: number): number {
  let step: Step;
  step = (x) => x + 1;
  let total = 0;
  for (let i = 0; i < 3; i++) {
    total += step(n);
    if (i > 0) step = (x) => -x;
  }
  return total;
}

export function maybe(n: number): number {
  let step: Step | undefined = (x) => x + 1;
  let total = 0;
  for (let i = 0; i < 3; i++) {
    total += step?.(n) ?? 1000;
    step = i === 0 ? (x) => x * 7 : undefined;
  }
  return total;
}
