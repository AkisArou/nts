// A root gets a whole-number copy of its body behind a test of its arguments
// only where the body repeats (`guards::worth_guarding`: a self-call, or a
// block in a real cycle). The two functions differ in that one thing: `looped`
// calls the two closures in a loop and gets `looped#whole`; `straightLine`
// calls one of them once and gets no copy, even though its class test's join
// block is allocated before the blocks that jump to it.
// expect-ir: all: looped#whole param seed is i32
// expect-ir: all: count call in looped == 5
// expect-ir: all: count call in straightLine == 2

export function looped(seed: number): number {
  const callbacks: ((value: number) => number)[] = [
    (value: number) => value * 2,
    (value: number) => value - 3,
  ];
  let total = 0;
  for (let i = 0; i < 3; i++) total += callbacks[(seed + i) & 1](seed + i);
  return total;
}

export function straightLine(seed: number): number {
  const callbacks: ((value: number) => number)[] = [
    (value: number) => value * 2,
    (value: number) => value - 3,
  ];
  return callbacks[seed & 1](seed + 1);
}
