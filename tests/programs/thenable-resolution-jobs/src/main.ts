// The whole trace is compared with Node. The ticker puts promise continuations
// before and after the synchronous `then` read and the queued `then` call.
async function ticks(): Promise<void> {
  for (let i = 1; i <= 8; i++) {
    await Promise.resolve(0);
    console.log("tick", i);
  }
}

class Value {
  then(resolve: (value: number) => void): void {
    console.log("fulfil job");
    resolve(7);
  }
}

class Nested {
  then(resolve: (value: Value) => void, reject: (reason: string) => void): void {
    console.log("nested job");
    resolve(new Value());
    reject("second callback");
    throw "after resolve";
  }
}

class Later {
  then(resolve: (value: number) => void, reject: (reason: string) => void): void {
    console.log("later job");
    queueMicrotask(() => {
      console.log("later callback");
      resolve(13);
      reject("too late");
    });
  }
}

class Throws {
  then(_resolve: (value: number) => void): void {
    console.log("throw job");
    throw "from then";
  }
}

class RejectsWithNumber {
  then(_resolve: (value: number) => void, reject: (reason: number) => void): void {
    reject(23);
  }
}

class RejectsWithoutArgument {
  then(_resolve: (value: number) => void, reject: () => void): void {
    reject();
  }
}

class GetterThrows {
  get then(): (resolve: (value: number) => void) => void {
    console.log("throwing get");
    throw "from getter";
  }
}

class GetterReturns {
  get then(): (resolve: (value: number) => void) => void {
    console.log("returning get");
    return (resolve: (value: number) => void): void => {
      console.log("getter job");
      resolve(17);
    };
  }
}

async function run(): Promise<void> {
  const ticker = ticks();
  try {
    console.log("before throw");
    await new Throws();
  } catch (reason) {
    console.log("caught", String(reason));
  }
  try {
    console.log("before get");
    await new GetterThrows();
  } catch (reason) {
    console.log("caught", String(reason));
  }
  console.log("getter", await new GetterReturns());
  console.log("nested", await new Nested());
  console.log("later", await new Later());
  try {
    await new RejectsWithNumber();
  } catch (reason) {
    console.log("number reason", String(reason));
  }
  try {
    await new RejectsWithoutArgument();
  } catch (reason) {
    console.log("omitted reason", String(reason));
  }
  await ticker;
}

async function syncWalk(): Promise<void> {
  for await (const value of [new Value(), new Later()]) {
    console.log("sync element", value);
  }
  try {
    for await (const value of [new Throws()]) {
      console.log("unexpected element", value);
    }
  } catch (reason) {
    console.log("sync caught", String(reason));
  }
}

class SyncIterator {
  [Symbol.iterator](): SyncIterator {
    return this;
  }

  next() {
    return { done: false as const, value: 1 };
  }

  return() {
    return { done: true as const, value: new Throws() };
  }
}

async function syncClose(): Promise<void> {
  try {
    for await (const value of new SyncIterator()) {
      console.log("before close", value);
      break;
    }
  } catch (reason) {
    console.log("close caught", String(reason));
  }
}

async function* values(): AsyncGenerator<number, number, unknown> {
  yield new Value();
  return new Later();
}

async function asyncWalk(): Promise<void> {
  for await (const value of values()) {
    console.log("async element", value);
  }
}

async function returning(): Promise<number> {
  return new Value();
}

async function reactions(): Promise<void> {
  console.log("async return", await returning());
  console.log("all", (await Promise.all([new Value()]))[0]);
  console.log("race", await Promise.race([new Value()]));
  const reaction = await Promise.resolve(0).then<unknown>(() => new Value());
  console.log("reaction", typeof reaction === "number" ? reaction : -1);
}

async function maybeThenable(usePromise: boolean): Promise<void> {
  const value: Promise<number> | Value = usePromise ? Promise.resolve(19) : new Value();
  console.log("union", await value);
}

async function main(): Promise<void> {
  await run();
  await syncWalk();
  await syncClose();
  await asyncWalk();
  await reactions();
  await maybeThenable(true);
  await maybeThenable(false);
}

void main();
