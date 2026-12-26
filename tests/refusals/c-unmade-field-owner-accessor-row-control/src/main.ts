// expect: emit-c -> lacks-c A__m_
//
// Kept as a guard: the emitted C must not hold the name (#1795).
//
// The control for c-unmade-field-owner-accessor-row: `f` returns `i.m()`
// with no read of `i.p`, so `A` owns no field family, and its row waits for
// an allocation, which only the refused `g` makes.
interface I {
  readonly p: string;
  m(): number;
}
class A implements I {
  readonly q = 0;
  readonly p = "a";
  m(): number { return 1; }
}
export function f(i: I): number {
  return i.m();
}
export function g(): I {
  return /(a)\1/.test("") ? new A() : new A();
}
