// run: check
//
// #488: a hole in number[] has no occupancy representation. Spreading it
// supplies one undefined to an erased rest array, but the typed read yields
// the same zero as the dense control.
type Callback = (...xs: number[]) => number;

function rest(...xs: unknown[]): number {
  return xs.length * 100 + (xs[0] === undefined ? 1 : 0);
}

export function spreadHole(): number {
  const handlers: Callback[] = [rest];
  const xs = new Array<number>(1);
  return handlers[0](...xs);
}

export function spreadZero(): number {
  const handlers: Callback[] = [rest];
  const xs = [0];
  return handlers[0](...xs);
}
