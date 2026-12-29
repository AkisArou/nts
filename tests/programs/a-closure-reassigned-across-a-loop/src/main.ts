// A binding that starts as one closure literal and is given another inside a
// loop calls the one it holds. C and LLVM called the first literal's body on
// the second one's captures, and the JVM declined the store, because the loop's
// join was typed as the first literal's own class (`hir/lower/branch_values.rs`,
// `carried_type`; #1826).
//
// The controls: `holdsOne` is never given another closure and keeps its direct
// call. a-closure-reassigned-across-a-loop-control declares the binding with no
// closure to start from.
//
// expect-ir: all: no call.closure in holdsOne
// expect-ir: all: no instanceof in holdsOne

export function holdsOne(n: number): number {
  let reader = (): number => n;
  let total = 0;
  for (let round = 0; round < 3; round++) total += reader();
  return total;
}

export function readsTheLastRound(n: number): number {
  let reader = (): number => n;
  for (let round = 0; round < 3; round++) {
    const xs: number[] = [round, n];
    reader = () => xs.length + xs[0]!;
  }
  return reader();
}

export function readsEveryRound(n: number): number {
  let reader = (): number => n;
  let total = 0;
  let round = 0;
  while (round < 3) {
    total = total * 10 + reader();
    const text = "ab" + round;
    reader = () => text.length;
    round++;
  }
  return total;
}

export function maybeNever(n: number): number {
  let reader = (): number => n;
  for (let round = 0; round < n && round < 3; round++) {
    const text = "abc" + round;
    reader = () => text.length;
  }
  return reader();
}

export function throughASwitch(n: number): number {
  let reader = (): number => n;
  const text = "abc" + n;
  switch (n) {
    case 0:
      reader = () => text.length;
      break;
    case 1:
      reader = () => text.length + 1;
  }
  return reader();
}

export function throughAnObjectPattern(n: number): number {
  let reader = (): number => n;
  for (let round = 0; round < 2; round++) {
    const text = "abc" + round;
    ({ reader } = { reader: (): number => text.length });
  }
  return reader();
}

export function throughASwap(n: number): number {
  const text = "abc" + n;
  let one = (): number => n;
  let other = (): number => text.length;
  for (let round = 0; round < 3; round++) [one, other] = [other, one];
  return one() * 100 + other();
}

export function maybeAbsent(n: number): number {
  let reader: (() => number) | undefined = (): number => n;
  let total = 0;
  for (let round = 0; round < 4; round++) {
    total = total * 10 + (reader ? reader() : 7);
    const text = "ab" + round;
    reader = round === 1 ? undefined : () => text.length;
  }
  return total;
}
