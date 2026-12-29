// expect: NTS1001 a `throw()` handed down by `yield*` to a synchronous iterator
//
// A `throw()` sent to a generator standing at a `yield*` goes to the iterator it
// delegates to, which may have a `throw` of its own to answer it. `next()` and
// `return()` compile, in `tests/programs/a-yield-star-in-an-async-generator`.
class Numbers {
  at = 0;
  next(): IteratorResult<number> {
    this.at++;
    return this.at < 4 ? { value: this.at, done: false } : { value: 0, done: true };
  }
  throw(): IteratorResult<number> {
    return { value: 99, done: false };
  }
  [Symbol.iterator](): Numbers {
    return this;
  }
}
async function* over(): AsyncGenerator<number> {
  yield* new Numbers();
}
export async function thrownInto(n: number): Promise<number> {
  const steps = over();
  await steps.next();
  const answer = await steps.throw(n);
  return answer.done ? 0 : answer.value;
}
