function* declared(fail: boolean): Generator<string> {
  yield "first";
  if (fail) throw new RangeError("declared");
  yield "second";
}

const expression = function* (fail: boolean): Generator<string> {
  yield "first";
  if (fail) throw new RangeError("expression");
  yield "second";
};

function drain(it: Generator<string>): string {
  let text = "";
  for (const value of it) text += value;
  return text;
}

export function authored(useExpression: boolean, fail: boolean): string {
  const values = useExpression ? expression(fail) : declared(fail);
  try {
    return drain(values);
  } catch (reason) {
    return (reason as Error).message;
  }
}

function* guarded(): Generator<string> {
  try {
    yield "ready";
    yield "quiet";
  } catch (reason) {
    yield (reason as Error).message;
  } finally {
    yield "finally";
  }
  yield "after";
}

const guardedExpression = function* (): Generator<string> {
  try {
    yield "ready";
    yield "quiet";
  } catch (reason) {
    yield (reason as Error).message;
  } finally {
    yield "finally";
  }
  yield "after";
};

function sent(it: Generator<string>): string {
  const result = it.throw(new Error("sent"));
  return result.done ? "done" : result.value;
}

function read(it: Generator<string>): string {
  const result = it.next();
  return result.done ? "done" : result.value;
}

class Holder {
  constructor(public values: Generator<string>) {}

  send(): string {
    const result = this.values.throw(new Error("field"));
    return result.done ? "done" : result.value;
  }
}

export function throughField(): string {
  const holder = new Holder(guardedExpression());
  const first = read(holder.values);
  return first + ";" + holder.send() + ";" + read(holder.values);
}

export function inTry(): string {
  const values = guarded();
  values.next();
  try {
    const result = values.throw(new Error("direct"));
    return result.done ? "done" : result.value;
  } catch (reason) {
    return "escaped " + (reason as Error).message;
  }
}

export function throughParameter(useExpression: boolean, started: boolean): string {
  const values = useExpression ? guardedExpression() : guarded();
  if (started) values.next();
  let answer = "";
  try {
    answer = sent(values);
  } catch (reason) {
    answer = (reason as Error).message;
  }
  return answer + ";" + read(values);
}

export function unguarded(started: boolean): string {
  const values = expression(false);
  if (started) values.next();
  let answer = "";
  try {
    answer = sent(values);
  } catch (reason) {
    answer = (reason as Error).message;
  }
  return answer + ";" + read(values);
}

function* cleanup(): Generator<string> {
  try {
    yield "ready";
  } finally {
    yield "cleanup";
  }
}

export function throughFinally(): string {
  const values = cleanup();
  values.next();
  const second = sent(values);
  try {
    return second + ";" + read(values);
  } catch (reason) {
    return second + ";" + (reason as Error).message;
  }
}

let active: Generator<string> = guarded();

function* callsItself(): Generator<string> {
  active.throw(new Error("reentrant"));
  yield "ready";
}

export function executing(): string {
  active = callsItself();
  try {
    return read(active);
  } catch (reason) {
    return (reason as Error).message + ";" + read(active);
  }
}
