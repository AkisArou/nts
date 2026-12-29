// expect: NTS1001 reading `value` off an iterator result that may be finished
//
// `next()` on an async generator is a request with a promise of its own, and it
// compiles: `tests/programs/an-async-generator-asked-by-hand` holds what it
// answers and when. What is left here is the read. `r` may be the finished
// result, whose `value` is `undefined`, and the slot holds a number. The same
// read after `if (!r.done)` compiles, which that fixture does throughout.
async function* g() {
  yield 1;
}
async function main() {
  const r = await g().next();
  if (r.value !== 1) throw new Error("next() did not answer the first value");
}
main();
