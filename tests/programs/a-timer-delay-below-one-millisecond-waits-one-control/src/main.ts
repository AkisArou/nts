// The control for a-timer-delay-below-one-millisecond-waits-one: every delay
// is 1 ms, so the timers run in the order they were made on any runtime.

const order: string[] = [];
setTimeout(() => { order.push("one"); }, 1);
setTimeout(() => { order.push("zero"); }, 1);
setTimeout(() => { order.push("negative"); }, 1);
setTimeout(() => { order.push("nan"); }, 1);
setTimeout(() => { order.push("omitted"); }, 1);
setTimeout(() => { order.push("huge"); }, 1);
setTimeout(() => { order.push("fraction"); }, 1);
setTimeout(() => { console.log(order.join(",")); }, 20);

export function next(n: number): number {
  return n + 1;
}
