function* values(fail: boolean): Generator<string> {
  yield "first";
  if (fail) throw new RangeError("step");
  yield "second";
}

function step(g: Generator<string>): string {
  const result = g.next();
  return result.done ? "done" : result.value;
}

export function throughNext(fail: boolean): string {
  const g = values(fail);
  const first = step(g);
  let second = "";
  try {
    second = step(g);
  } catch (error) {
    second = (error as Error).message;
  }
  return first + ";" + second + ";" + String(g.next().done);
}

export function directNext(fail: boolean): string {
  const g = values(fail);
  g.next();
  try {
    const second = g.next();
    return second.done ? "done" : second.value;
  } catch (error) {
    return (error as Error).message;
  }
}

function* cleanup(fail: boolean): Generator<string> {
  try {
    yield "open";
  } finally {
    if (fail) throw new RangeError("close");
  }
}

function close(g: Generator<string>): boolean {
  return g.return(undefined).done === true;
}

export function throughReturn(fail: boolean): string {
  const g = cleanup(fail);
  const first = step(g);
  let result = "";
  try {
    result = String(close(g));
  } catch (error) {
    result = (error as Error).message;
  }
  return first + ";" + result + ";" + String(g.next().done);
}

class Holder {
  steps: Generator<string>;

  constructor(steps: Generator<string>) {
    this.steps = steps;
  }

  advance(): string {
    const result = this.steps.next();
    return result.done ? "done" : result.value;
  }
}

export function throughField(fail: boolean): string {
  const holder = new Holder(values(fail));
  const first = holder.advance();
  try {
    return first + ";" + holder.advance();
  } catch (error) {
    return first + ";" + (error as Error).message;
  }
}

async function advanceInAsyncBody(fail: boolean): Promise<string> {
  const steps = values(fail);
  var first = step(steps);
  let second = steps.next();
  return first + ";" + (second.done ? "done" : second.value);
}

export async function throughAsyncBody(fail: boolean): Promise<string> {
  try {
    return await advanceInAsyncBody(fail);
  } catch (error) {
    return (error as Error).message;
  }
}

function mayThrow(n: number): void {
  if (n < 0) throw new RangeError("negative");
}

function* branching(n: number): Generator<string> {
  if (n > 0) {
    mayThrow(n);
    yield "left";
    yield "left again";
  } else {
    yield "right";
    yield "right again";
  }
}

export function steady(n: number): string {
  const steps = branching(n);
  const first = steps.next();
  const second = steps.next();
  return (first.done ? "done" : first.value) + "/" + (second.done ? "done" : second.value);
}

export function afterChangingHandler(n: number): string {
  const steps = branching(n);
  const first = steps.next();
  try {
    const second = steps.next();
    return (first.done ? "done" : first.value) + "/" + (second.done ? "done" : second.value);
  } catch {
    return "caught";
  }
}
