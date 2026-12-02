// expect: NTS1001 an indexed read after a captured literal member changes its index or storage (see #1296)
//
// A captured literal member pops an array while a recursive caller is on the
// stack, and an outer activation of that caller reads the array afterwards.
// In node, readAfterRecursiveShrink(7) answers -5 and readAfterBackEdgeShrink(7)
// answers 660 + (-5 * 10) = 610: the read misses the popped element. Both must
// refuse.
//
// readAfterBackEdgeShrink binds the popped array to the reading parameter only
// through the recursive call (the arguments are swapped on each level), never
// through the call that enters the recursion.

interface Target {
  shrink(): void;
}

function dispatch(target: Target, current: number[], spare: number[], count: number): number {
  if (count > 0) {
    dispatch(target, spare, current, count - 1);
    return current[2] ?? -5;
  }
  target.shrink();
  return 0;
}

export function readAfterRecursiveShrink(value: number): number {
  const watched = [value * 3, 22, 33];
  const spare = [value * 6, 44, 66];
  const target: Target = {
    shrink: () => {
      if (value > 0) watched.pop();
    },
  };
  return dispatch(target, watched, spare, 1);
}

function swapping(target: Target, current: number[], spare: number[], count: number): number {
  if (count > 0) {
    const inner = swapping(target, spare, current, count - 1);
    return (current[2] ?? -5) * 10 + inner;
  }
  target.shrink();
  return 0;
}

export function readAfterBackEdgeShrink(value: number): number {
  const watched = [value * 3, 22, 33];
  const spare = [value * 6, 44, 66];
  const target: Target = {
    shrink: () => {
      if (value > 0) watched.pop();
    },
  };
  return swapping(target, spare, watched, 2);
}
