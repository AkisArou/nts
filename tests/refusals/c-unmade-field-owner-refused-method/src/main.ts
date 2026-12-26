// expect: emit-c -> lacks-c nts$refused$A$
//
// Kept as a guard: the emitted C must not hold the name (#1795).
//
// A class nothing makes owns an interface field family, and its method is
// refused. `f` reads `i.p` through `I`, which makes `A` an owner of the
// family for `p`; only `g`, which is refused (a backreference), makes an `A`.
// The family owes an accessor at every owner, and reachability kept the
// owner's whole row for it: `A#m`'s refused stub (`nts$refused$A$N`) stayed,
// and C, which names an unmade class's methods from no table, emitted it as a
// static nothing calls (-Wunused-function). The control differs in one line:
// `f` returns `i.m()`, with no read of `i.p`, so `A` owns no family.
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
  return i.p.length + i.m();
}
export function g(): I {
  return /(a)\1/.test("") ? new A() : new A();
}
