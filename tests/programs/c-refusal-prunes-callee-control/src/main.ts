interface I {
  m(): number;
}
class A implements I {
  m(): number { return 1; }
}
function helper(n: number): number { return n + 1; }
export function f(i: I): number {
  return helper(i.m());
}

// A callable export for the corpus to compare in both projects.
export function surviving(n: number): number { return n + 2; }
