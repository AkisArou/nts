// expect: a `next` call through an interface whose method declares a rest parameter, answered by an object literal's method
//
// `it.next()` with no argument still packs `Iterator`'s rest (`...[value]: [] | [TNext]`) into
// one array, an empty one. Where only an object literal implements `Iterator<number>`, the call
// names the literal's `next` directly, and that body declares no position for the array: the
// call was invalid HIR (`CallArgumentCount`). Refused by name until the literal's body takes the
// arguments the interface declares. Node prints `10 31 63` for n = 0, 1, 3.
//
// The control, `tests/programs/a-no-argument-next-on-an-object-literal-at-its-own-type`,
// differs in one thing: `counter` returns the literal at its own type, not as `Iterator<number>`.
//
// Each count stops at 8: the generated cases pass n up to 2^53 - 1, and every
// behaviour shows within a few rounds.

function counter(): Iterator<number> {
  let n = 0;
  return {
    next(): IteratorResult<number> {
      n++;
      return n > 3 ? { value: 0, done: true } : { value: n * 10, done: false };
    },
  };
}

export function stepped(n: number): number {
  const count = Math.min(n, 8);
  const it = counter();
  let total = n;
  for (let i = 0; i < count + 1; i++) {
    const r = it.next();
    if (!r.done) total += r.value;
  }
  return total;
}
