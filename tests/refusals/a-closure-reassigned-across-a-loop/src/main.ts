// expect: emit-jvm -> `Closure0` carries state, so this backend emits it as a class rather than an interface
//
// A binding that starts as one closure literal and is reassigned another
// inside a loop. The JVM declines it (#1826): the binding takes the first
// literal's class, which carries state (`n`), and the loop's literal is a
// sibling class, not a subclass. The control,
// a-closure-reassigned-across-a-loop-control, declares the binding without a
// closure initializer, so it only ever holds the loop's literal, and compiles
// on the JVM. C and LLVM compile this program but answer wrongly:
// tests/outcomes/a-closure-reassigned-across-a-loop-calls-the-first-body and
// its `-llvm` twin. Found by #1126's route probe for a returned closure.
export function readsTheLastRound(n: number): number {
  let reader = (): number => n;
  for (let round = 0; round < 3; round++) {
    const xs: number[] = [round, n];
    reader = () => xs.length + xs[0]!;
  }
  return reader();
}
