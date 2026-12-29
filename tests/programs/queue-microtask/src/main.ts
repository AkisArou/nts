// `queueMicrotask(callback)`: the callback is a job of the queue promise
// reactions run from, so the two interleave in the order they were queued, and
// a job queued from a job runs before control returns to the caller's caller.

/** The control: the same order from a reaction on a settled promise. */
export async function reactions(n: number): Promise<string> {
  const log: string[] = [];
  void Promise.resolve().then(() => {
    log.push("a" + n);
  });
  log.push("sync");
  await Promise.resolve();
  return log.join();
}

export async function queued(n: number): Promise<string> {
  const log: string[] = [];
  queueMicrotask(() => {
    log.push("a" + n);
  });
  log.push("sync");
  await Promise.resolve();
  return log.join();
}

export async function interleaved(n: number): Promise<string> {
  const log: string[] = [];
  queueMicrotask(() => log.push("job 1"));
  void Promise.resolve()
    .then(() => {
      log.push("reaction 1");
    })
    .then(() => {
      log.push("reaction 2");
    });
  queueMicrotask(() => {
    log.push("job 2");
    queueMicrotask(() => log.push("nested"));
  });
  for (let turn = 0; turn < (n & 7); turn++) await Promise.resolve();
  return log.join();
}

function record(this: void): void {
  shared.push(shared.length);
}
const shared: number[] = [];

export async function named(): Promise<number> {
  const before = shared.length;
  queueMicrotask(record);
  const callback: () => void = shared.length > 1000 ? () => {} : record;
  queueMicrotask(callback);
  await Promise.resolve();
  return shared.length - before;
}
