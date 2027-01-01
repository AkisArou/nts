// `Promise.all` and `Promise.race` over more than an array of one kind of
// promise (`hir/lower/promise_combinators.rs`): a tuple of values represented
// differently, which the program builds once the last element has settled, and
// elements that are not promises, which settle at once.
//
// The control is an array of one kind, which the runtime collects.

async function later<T>(value: T, turns: number): Promise<T> {
  for (let turn = 0; turn < turns; turn++) await Promise.resolve();
  return value;
}

export async function control(n: number): Promise<number> {
  const [left, right] = await Promise.all([later(n, 2), later(n + 1, 0)]);
  return left * 10 + right;
}

export async function mixed(n: number): Promise<string> {
  const [count, text, flag] = await Promise.all([later(n, 1), later("t" + n, 3), later(n > 2, 0)]);
  return `${count + 1} ${text.length} ${flag === true} ${typeof flag}`;
}

export async function objects(n: number): Promise<string> {
  const [point, items, maybe] = await Promise.all([later({ x: n, y: 1 }, 2), later([n, n], 0), later(n > 2 ? "m" : null, 1)]);
  return `${point.x + point.y} ${items.length} ${maybe === null}`;
}

export async function withValues(n: number): Promise<string> {
  const [count, text, own] = await Promise.all([n, later("late", 2), { id: n }]);
  return `${count} ${text} ${own.id}`;
}

export async function aNamedTuple(n: number): Promise<string> {
  const pair: [Promise<number>, Promise<string>] = [later(n, 0), later("b", 1)];
  const both: Promise<[number, string]> = Promise.all(pair);
  const [count, text] = await both;
  return text + count;
}

async function fails(reason: string, turns: number): Promise<number> {
  await later(0, turns);
  throw new RangeError(reason);
}

export async function theFirstRejection(n: number): Promise<string> {
  try {
    const [count, text] = await Promise.all([fails("slow " + n, 4), later("never read", 1), fails("quick " + n, 2)]);
    return "none " + count + text;
  } catch (error) {
    return error instanceof RangeError ? error.message : "other";
  }
}

/** The result settles in the turn its last element does. */
export async function order(n: number): Promise<string> {
  const log: string[] = [];
  const tuple = Promise.all([later(n, 1), later("a", 2)]).then(() => {
    log.push("tuple");
  });
  const array = Promise.all([later("b", 1), later("a", 2)]).then(() => {
    log.push("array");
  });
  for (let turn = 0; turn < 8; turn++) {
    log.push(String(turn));
    await Promise.resolve();
  }
  await tuple;
  await array;
  return log.join();
}

export async function aSharedSourceSettlesOnce(n: number): Promise<string> {
  const { promise, resolve, reject } = Promise.withResolvers<number>();
  const log: string[] = [];
  const tuple = Promise.all([promise, "plain", promise]).then(([a, label, b]) => {
    log.push(`${label} ${a} ${b}`);
  });
  const control = Promise.all([promise, Promise.resolve("plain"), promise]).then(([a, label, b]) => {
    log.push(`control ${label} ${a} ${b}`);
  });
  const input: (number | Promise<number>)[] = [promise, n + 1, promise];
  const array = Promise.all(input).then(values => {
    log.push(values.join());
  });
  promise.then(() => { log.push("source"); });
  resolve(n);
  reject(new RangeError("second settlement"));
  resolve(n + 10);
  queueMicrotask(() => { log.push("microtask"); });
  await tuple;
  await control;
  await array;
  return log.join("|");
}

export async function rejectionJobs(n: number): Promise<string> {
  const log: string[] = [];
  const late = fails("later " + n, 3);
  const early = Promise.reject(new TypeError("first " + n));
  const tuple = Promise.all([late, "plain", early, late]).catch(error => {
    log.push(error instanceof TypeError ? error.message : "other tuple rejection");
  });
  const sources: Promise<number>[] = [late, early, late];
  const array = Promise.all(sources).catch(error => {
    log.push(error instanceof TypeError ? error.message : "other array rejection");
  });
  early.catch(() => { log.push("source"); });
  queueMicrotask(() => { log.push("microtask"); });
  await tuple;
  await array;
  await late.catch(() => {});
  return log.join("|");
}

export async function valuesOfOneKind(n: number): Promise<string> {
  const numbers = [n, n + 1, 3];
  const all = await Promise.all(numbers);
  const some = await Promise.all([n, later(n * 2, 2), 5]);
  const none = await Promise.all([] as number[]);
  return `${all.join()} ${all === numbers} ${some.join()} ${none.length}`;
}

export async function raced(n: number): Promise<string> {
  const value = await Promise.race([later("slow", 3), "now " + n]);
  const quick = await Promise.race([later(n, 3), later(n + 1, 1)]);
  return `${value} ${quick}`;
}

export async function unknowns(n: number): Promise<string> {
  const elements: unknown[] = [n, later("text", 2), null, later(n, 0)];
  const all = await Promise.all(elements);
  let text = "";
  for (const each of all) text += typeof each + ",";
  return text + (all[0] === all[3]);
}

/** `Promise.resolve` of a promise is that promise, whatever it is held as. */
export async function resolved(n: number): Promise<string> {
  const first = Promise.resolve(n);
  const held: unknown = first;
  const again = Promise.resolve(held);
  return `${Promise.resolve(first) === first} ${again === held} ${await again}`;
}
