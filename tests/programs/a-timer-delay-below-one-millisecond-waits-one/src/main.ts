// `setTimeout` waits 1 ms for any delay outside [1, 2^31 - 1]: 0, a negative,
// NaN, an omitted delay and one past 2^31 - 1 all join the 1 ms timers, in the
// order they were made. A runtime that kept 0 as 0 ran those first
// (tests/typescript/timer-routes/ordering-defaults-discriminated-callback.ts).
// The control makes every delay 1.

const order: string[] = [];
setTimeout(() => { order.push("one"); }, 1);
setTimeout(() => { order.push("zero"); }, 0);
setTimeout(() => { order.push("negative"); }, -3);
setTimeout(() => { order.push("nan"); }, NaN);
setTimeout(() => { order.push("omitted"); });
setTimeout(() => { order.push("huge"); }, 2 ** 31);
setTimeout(() => { order.push("fraction"); }, 0.5);
setTimeout(() => { console.log(order.join(",")); }, 20);

export function next(n: number): number {
  return n + 1;
}
