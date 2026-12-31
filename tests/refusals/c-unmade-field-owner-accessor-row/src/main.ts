// expect: emit-c -> lacks-c A__m_
//
// Kept as a guard: the emitted C must not hold the name (#1795).
//
// The field is not where the face holds it (`q` comes first), so the family
// for `p` has a real accessor row at its owner `A`, which nothing makes: only
// `g`, which calls `eval` and is refused, makes an `A`. The family keeps that
// accessor entry. It kept the whole row, so `A#m` stayed in a method table no
// instance can use. The read of `i.p` asks for no `A` either: nothing passes
// the test, which goes with the accessor's call. The control differs in one
// line: `f` returns `i.m()`, with no read of `i.p`.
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
  return i.p.length + i.m();
}
export function g(): I {
  return eval("false") ? new A() : new A();
}
