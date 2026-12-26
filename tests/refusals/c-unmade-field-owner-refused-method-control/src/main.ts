// expect: emit-c -> lacks-c nts$refused$A$
//
// Kept as a guard: the emitted C must not hold the name (#1795).
//
// The control for c-unmade-field-owner-refused-method: `f` returns `i.m()`
// with no read of `i.p`, so `A` owns no field family, and its row waits for
// an allocation, which only the refused `g` makes. No stub of `A#m` stays.
interface I {
  readonly p: string;
  m(): number;
}
class A implements I {
  readonly p = "a";
  m(): number { return /(a)\1/.test("aa") ? 1 : 0; }
}
class B implements I {
  readonly p = "b";
  m(): number { return 2; }
}
export function f(i: I): number {
  return i.m();
}
export function g(): I {
  return /(a)\1/.test("") ? new A() : new A();
}
