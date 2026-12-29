// expect: an object whose literals write its keys `label`, `width` in more than one order
//
// Two literals each write every property `Early` requires, in different orders.
// One layout has one order, so neither decides: the keys are refused by name,
// whichever literal comes first in the file. `Late` is `Early` with its
// literals the other way round, and is refused for the same reason.
//
// The control's literals agree.

interface Early {
  size?: number;
  label: string;
  width: number;
}

interface Late {
  count?: number;
  title: string;
  height: number;
}

interface Control {
  depth?: number;
  tone: string;
  shade: number;
}

export function early(n: number): string {
  const one: Early = { label: "a", width: n };
  const two: Early = { width: n, label: "b" };
  return Object.keys(one).concat(Object.keys(two)).join();
}

export function late(n: number): string {
  const two: Late = { height: n, title: "b" };
  const one: Late = { title: "a", height: n };
  return Object.keys(one).concat(Object.keys(two)).join();
}

export function control(n: number): string {
  const one: Control = { shade: n, tone: "a" };
  const two: Control = { depth: n, shade: n, tone: "b" };
  return Object.keys(one).concat(Object.keys(two)).join();
}
