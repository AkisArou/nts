// expect: emit-c --napi -> NTS2006 no declaration for `I#m` to take a signature from

interface I {
  m(): number;
}
class A implements I {
  m(): number { return /(a)\1/.test("aa") ? 1 : 0; }
}
function helper(n: number): number { return n + 1; }
export function f(i: I): number {
  return helper(i.m());
}

// A callable export for the corpus to compare in both projects.
export function surviving(n: number): number { return n + 2; }
