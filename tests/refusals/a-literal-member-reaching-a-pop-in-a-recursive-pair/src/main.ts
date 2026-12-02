// expect: NTS1001 an indexed read after a captured literal member changes its index or storage (see #1296)
//
// The member calls into a pair of mutually recursive helpers, and only the
// second of them pops the captured array. Whether the member can mutate is
// decided once for the whole component, so the pop counts for the member,
// and the read after it must refuse. The control without the pop is
// tests/programs/a-literal-member-calling-a-reading-recursive-pair.

interface Target {
  touch(): void;
}

function ping(items: number[], count: number): void {
  if (count > 0) pong(items, count - 1);
}

function pong(items: number[], count: number): void {
  if (count === 0) items.pop();
  ping(items, count);
}

export function readAfterMateShrink(value: number): number {
  const watched = [value * 3, 22, 33];
  const target: Target = {
    touch: () => {
      if (value > 0) ping(watched, 1);
    },
  };
  target.touch();
  return watched[2] ?? -5;
}
