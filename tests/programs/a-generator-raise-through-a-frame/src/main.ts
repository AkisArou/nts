// Stepping a generator through a frame can throw to the stepping function,
// through its callers, or through a loop whose iterator must be closed.
let log = "";

function* values(fail: boolean): Generator<number> {
  try {
    yield 1;
    if (fail) throw new RangeError("step");
    yield 2;
  } finally {
    log += "inner;";
  }
}

function* quiet(): Generator<number> {
  yield 3;
}

function sum(source: Generator<number>): number {
  let total = 0;
  for (const value of source) total += value;
  return total;
}

function forward(source: Generator<number>): number {
  return sum(source);
}

export function twoCallersUp(fail: boolean): string {
  log = "";
  try {
    log += String(forward(values(fail)));
  } catch (error) {
    log += (error as Error).message;
  }
  return log;
}

export function inThisFunction(fail: boolean): string {
  log = "";
  const source: Generator<number> = fail ? values(true) : quiet();
  try {
    let total = 0;
    for (const value of source) total += value;
    log += String(total);
  } catch (error) {
    log += (error as Error).message;
  }
  return log;
}

export function directControl(fail: boolean): string {
  log = "";
  try {
    let total = 0;
    for (const value of values(fail)) total += value;
    log += String(total);
  } catch (error) {
    log += (error as Error).message;
  }
  return log;
}

class ClosingValue {
  constructor(readonly fail: boolean) {}

  toString(): string {
    if (this.fail) throw new Error("close");
    return "converted;";
  }
}

function* outer(fail: boolean): Generator<number> {
  try {
    yield 10;
  } finally {
    log += "outer;";
    log += String(new ClosingValue(fail));
  }
}

function nested(source: Generator<number>): void {
  for (const o of outer(true)) {
    for (const i of source) log += String(o + i) + ";";
  }
}

export function closesOuter(fail: boolean): string {
  log = "";
  try {
    nested(values(fail));
  } catch (error) {
    log += (error as Error).message;
  }
  return log;
}

function make(fail: boolean): Generator<number> {
  return outer(fail);
}

export function closeAfterBreak(fail: boolean): string {
  log = "";
  try {
    for (const value of make(fail)) {
      log += String(value) + ";";
      break;
    }
  } catch (error) {
    log += (error as Error).message;
  }
  return log;
}

function* delegate(source: Generator<number>): Generator<number> {
  yield* source;
}

export function throughYieldStar(fail: boolean): string {
  log = "";
  try {
    log += String(sum(delegate(values(fail))));
  } catch (error) {
    log += (error as Error).message;
  }
  return log;
}

async function* asynchronous(fail: boolean): AsyncGenerator<number> {
  yield 1;
  if (fail) throw new RangeError("async step");
  yield 2;
}

export async function asyncControl(fail: boolean): Promise<string> {
  let total = 0;
  try {
    for await (const value of asynchronous(fail)) total += value;
    return String(total);
  } catch (error) {
    return (error as Error).message;
  }
}
