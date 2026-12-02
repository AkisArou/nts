/*---
description: Erased calls to a known fixed target pass its arguments and preserve caught throws.
features: [ts-call-route-shape, ts-functions, ts-function-types, ts-errors, ts-class, ts-class-fields]
---*/
type Fixed = (n: number) => number;

function target(n: number): number {
  if (n < 0) throw new RangeError("negative");
  return n + 1;
}

class Holder { handler?: Fixed; }

function install(): Holder {
  const holder = new Holder();
  holder.handler = target;
  return holder;
}

export function ordinary(n: number): number {
  const holder = install();
  return holder.handler!(n);
}

export function raising(n: number): number {
  const holder = install();
  try { return holder.handler!(n); }
  catch (error) {
    if (!(error instanceof RangeError)) throw error;
    return -1;
  }
}

if (ordinary(2) !== 3 || raising(2) !== 3 || raising(-2) !== -1) {
  throw new Error("fixed target call");
}
