function* values(fail: boolean): Generator<number> {
  yield 1;
  if (fail) throw new RangeError("step");
  yield 2;
}

async function walkDirect(fail: boolean, pause: boolean): Promise<number> {
  if (pause) await 0;
  let total = 0;
  for (const value of values(fail)) total += value;
  return total;
}

async function walkParameter(source: Generator<number>): Promise<number> {
  let total = 0;
  for (const value of source) total += value;
  return total;
}

export async function direct(fail: boolean, pause: boolean): Promise<number> {
  try {
    return await walkDirect(fail, pause);
  } catch (reason) {
    return reason instanceof RangeError && reason.message === "step" ? -1 : -2;
  }
}

export async function throughParameter(fail: boolean): Promise<number> {
  try {
    return await walkParameter(values(fail));
  } catch (reason) {
    return reason instanceof RangeError && reason.message === "step" ? -1 : -2;
  }
}

async function walkExpression(fail: boolean): Promise<string> {
  const words = function* (): Generator<string> {
    yield "first";
    if (fail) throw new RangeError("closure");
    yield "second";
  };
  let text = "";
  for (const word of words()) text += word;
  return text;
}

export async function throughExpression(fail: boolean): Promise<string> {
  try {
    return await walkExpression(fail);
  } catch (reason) {
    return reason instanceof RangeError ? reason.message : "wrong error";
  }
}

class Values {
  constructor(public fail: boolean) {}

  *[Symbol.iterator](): Iterator<number> {
    yield 1;
    if (this.fail) throw new RangeError("method");
    yield 2;
  }
}

async function walkMethod(fail: boolean): Promise<number> {
  let total = 0;
  for (const value of new Values(fail)) total += value;
  return total;
}

export async function throughMethod(fail: boolean): Promise<number> {
  try {
    return await walkMethod(fail);
  } catch (reason) {
    return reason instanceof RangeError && reason.message === "method" ? -1 : -2;
  }
}

function* iterableValues(fail: boolean): IterableIterator<number> {
  yield* values(fail);
}

async function walkIterable(fail: boolean): Promise<number> {
  let total = 0;
  const source = iterableValues(fail);
  for (const value of source) total += value;
  return total;
}

export async function throughIterable(fail: boolean): Promise<number> {
  try {
    return await walkIterable(fail);
  } catch (reason) {
    return reason instanceof RangeError && reason.message === "step" ? -1 : -2;
  }
}
