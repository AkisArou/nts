// Of two rejections nobody handles, the one that rejected first is reported,
// however many handled ones come before, between and after them.
//
// The runtime notes a promise that rejects with nothing listening, and lets go
// of the noted ones that have a handler by the time its list fills. What it
// keeps has to keep its order: a list that filled a gap with its last entry
// would report "second" here.
//
// **Control:** `a-rejection-passed-through-a-then-is-reported`, one rejection
// that nobody handles and nothing to let go of.
function heard(count: number): void {
  for (let i = 0; i < count; i++) {
    Promise.reject("heard").catch(() => {});
  }
}

heard(100);
Promise.reject("first");
heard(100);
Promise.reject("second");
heard(100);
observe("rejected", "yes");
setTimeout(() => done(), 0);
