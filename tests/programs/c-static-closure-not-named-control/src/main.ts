// A spread call needs the closure's descriptor even when no emitted
// operation names its static instance. The control reads table.run.

function one(n: number): number { return n; }
const table = { run: one };
export function f(g: (...n: number[]) => number, a: number[]): number { return g(...a) + table.run(0); }

export function surviving(n: number): number { return n + 1; }
