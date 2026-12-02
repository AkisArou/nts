// run: check
//
// #488: both absences occupy the same null pointer in this tuple. The
// erased entry refuses an ambiguous slot. A present string survives shift.
type Pair = [string | null, string | undefined];
type Callback = (...xs: Pair) => number;

function first(...xs: unknown[]): number {
  return xs.length * 100 + (xs[0] === null ? 10 : 0) + (xs[0] === undefined ? 1 : 0);
}

function last(...xs: unknown[]): number {
  return xs.length * 100 + (xs[2] === null ? 10 : 0) + (xs[2] === undefined ? 1 : 0);
}

export function shifted(): number {
  const handlers: Callback[] = [first];
  const pair: Pair = [null, undefined];
  pair.shift();
  return handlers[0](...pair);
}

export function shiftApply(): number {
  const handlers: Callback[] = [first];
  const pair: Pair = [null, undefined];
  pair.shift();
  return handlers[0].apply(undefined, pair);
}

export function pushNull(): number {
  const handlers: Callback[] = [last];
  const pair: Pair = ["a", "b"];
  pair.push(null);
  return handlers[0](...pair);
}

export function shiftControl(): number {
  const handlers: Callback[] = [first];
  const pair: Pair = [null, undefined];
  return handlers[0](...pair);
}

export function shiftDense(): number {
  const handlers: Callback[] = [first];
  const pair: Pair = [null, "x"];
  pair.shift();
  return handlers[0](...pair);
}
