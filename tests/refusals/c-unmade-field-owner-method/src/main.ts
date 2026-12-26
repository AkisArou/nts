// expect: emit-c -> lacks-c A__m_
//
// Kept as a guard: the emitted C must not hold the name (#1795).
//
// A class nothing makes owns an interface field family, and its method is
// ordinary. `f` reads `i.p` through `I`, which makes `A` an owner of the
// family for `p`; only `g`, which is refused (a backreference), makes an `A`.
// Reachability kept the owner's whole row for the family, so `A#m` stayed,
// and C emitted it as a static nothing calls (-Wunused-function). The family
// owes only its accessor entries at an owner. The control differs in one
// line: `f` returns `i.m()`, with no read of `i.p`.
interface I {
  readonly p: string;
  m(): number;
}
class A implements I {
  readonly p = "a";
  m(): number { return 1; }
}
export function f(i: I): number {
  return i.p.length + i.m();
}
export function g(): I {
  return /(a)\1/.test("") ? new A() : new A();
}
