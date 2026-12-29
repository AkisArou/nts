// An executor's `resolve` and `reject` read as values
// (`hir/lower/promise_settlement.rs`): stored, passed on, captured and called
// later. Each is one function object per executor, and the first of the pair
// to be called wins, however either is reached.
//
// The control only calls them, where the executor stands.

type Settle<T> = (value: T | PromiseLike<T>) => void;

/** The control. */
export async function called(n: number): Promise<number> {
  return await new Promise<number>((resolve) => {
    resolve(n + 1);
  });
}

export async function stored(n: number): Promise<number> {
  let release: (value: number) => void = () => {};
  const gate = new Promise<number>((resolve) => {
    release = resolve;
  });
  release(n * 2);
  release(n * 3);
  return await gate;
}

export async function released(n: number): Promise<string> {
  const log: string[] = [];
  let finish: () => void = () => {};
  const done = new Promise<void>((resolve) => {
    finish = resolve;
  });
  const waiter = done.then(() => {
    log.push("released " + n);
  });
  log.push("before");
  finish();
  await waiter;
  return log.join();
}

function hand(value: number, resolve: Settle<number>, reject: (reason: unknown) => void): void {
  if (value > 4) reject(new RangeError("over " + value));
  else resolve(value);
}

export async function passed(n: number): Promise<string> {
  try {
    return "value " + (await new Promise<number>((resolve, reject) => hand(n, resolve, reject)));
  } catch (error) {
    return error instanceof RangeError ? "error " + error.message : "other";
  }
}

export async function captured(n: number): Promise<string> {
  const settles: Settle<string>[] = [];
  const texts = [1, 2, 3].map(
    (each) =>
      new Promise<string>((resolve) => {
        settles.push(resolve);
        const later = (): void => resolve("late");
        if (each === 2) later();
      }),
  );
  settles.forEach((settle, at) => settle("at " + (at + n)));
  return (await Promise.all(texts)).join();
}

export async function withAPromise(n: number): Promise<number> {
  let settle: Settle<number> = () => {};
  const outer = new Promise<number>((resolve) => {
    settle = resolve;
  });
  const inner = Promise.resolve(n + 0.5);
  settle(inner);
  settle(-1);
  return await outer;
}

function deferred<T>(): { promise: Promise<T>; resolve: Settle<T> } {
  let settle: Settle<T> | undefined;
  const promise = new Promise<T>((resolve) => {
    settle = resolve;
  });
  return { promise, resolve: (value) => settle?.(value) };
}

export async function generic(n: number): Promise<string> {
  const number = deferred<number>();
  const text = deferred<string>();
  const list = deferred<number[]>();
  number.resolve(n);
  text.resolve("t" + n);
  list.resolve([n, n]);
  return (await number.promise) + (await text.promise) + (await list.promise).length;
}

class Deferred {
  readonly promise: Promise<number>;
  resolve!: (value: number) => void;
  constructor() {
    this.promise = new Promise<number>((resolve) => {
      this.resolve = resolve;
    });
  }
}

export async function aField(n: number): Promise<number> {
  const deferred = new Deferred();
  const callback = (result: number): void => deferred.resolve(result);
  callback(n);
  return await deferred.promise;
}

export async function identity(n: number): Promise<boolean> {
  const seen: unknown[] = [];
  await new Promise<number>((resolve, reject) => {
    seen.push(resolve, resolve, reject);
    resolve(n);
  });
  return seen[0] === seen[1] && seen[0] !== seen[2] && typeof seen[2] === "function";
}
