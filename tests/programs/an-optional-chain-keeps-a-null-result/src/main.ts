class Payload {
  constructor(public z: number) {}
}

class Receiver {
  field: Payload | null;

  constructor(n: number) {
    this.field = n < 5 ? null : new Payload(n);
  }

  object(n: number): Payload | null {
    return n < 5 ? null : new Payload(n);
  }

  text(n: number): string | null {
    return n < 5 ? null : n === 7 ? "" : "text" + n;
  }

  array(n: number): number[] | null {
    return n < 5 ? null : [n, n + 1];
  }

  number(n: number): number | null {
    return n < 5 ? null : n - 7;
  }

  flag(n: number): boolean | null {
    return n < 5 ? null : n !== 7;
  }

  promise(n: number): Promise<number> | null {
    return n < 5 ? null : Promise.resolve(n);
  }

  async always(n: number): Promise<number> {
    return n;
  }
}

function pick(n: number): Receiver | undefined {
  return n > 1 ? new Receiver(n) : undefined;
}

function read(n: number): Payload | null {
  return new Receiver(n).object(n);
}

export function instance(n: number): string {
  const receiver = pick(n);
  const object = receiver?.object(n);
  const text = receiver?.text(n);
  const array = receiver?.array(n);
  return [
    String(object === null), String(object === undefined), typeof object,
    String(receiver?.object(n)?.z), String((receiver?.object(n))?.z),
    String(receiver?.text(n)?.length), String(text ?? "fallback"),
    String(array === null), String(receiver?.array(n)?.[0]),
    String(receiver?.number(n) ?? -100), String(receiver?.flag(n) ?? true),
  ].join("|");
}

export function otherLinks(n: number): string {
  const field = pick(n)?.field;
  const fn = n > 1 ? read : undefined;
  const called = fn?.(n);
  return [
    String(field === null), String(field === undefined), String(pick(n)?.field?.z),
    String(called === null), String(called === undefined), String(called?.z),
  ].join("|");
}

export function stored(n: number): string {
  let receiver: Receiver | undefined;
  if (n > 1) receiver = new Receiver(n);
  var value = receiver?.object(n);
  if (n >= 9) value = new Payload(n + 1);
  const report = (): string => {
    if (value === null) return "null";
    if (value === undefined) return "undefined";
    return String(value.z);
  };
  return report();
}

export function evaluation(n: number): string {
  let calls = 0;
  const argument = (): number => {
    calls += 1;
    return n;
  };
  const value = pick(n)?.object(argument());
  return String(calls) + "|" + String(value === null) + "|" + String(value === undefined);
}

export async function awaitNullable(n: number): Promise<string> {
  const answer = await pick(n)?.promise(n);
  return String(answer === null) + "|" + String(answer === undefined) + "|" + String(answer);
}

function addOne(n: number): number {
  return n + 1;
}

export async function awaitReaction(n: number): Promise<string> {
  return String(await pick(n)?.promise(n)?.then(addOne));
}

export async function awaitPresent(n: number): Promise<string> {
  return String(await pick(n)?.always(n));
}

export async function control(n: number): Promise<string> {
  const receiver = new Receiver(n);
  const object = receiver.object(n);
  const text = receiver.text(n);
  const array = receiver.array(n);
  const answer = await receiver.always(n);
  return [
    String(object === null), String(object === undefined), typeof object,
    String(object?.z), String(text?.length), String(text ?? "fallback"),
    String(array === null), String(array?.[0]), String(receiver.number(n) ?? -100),
    String(receiver.flag(n) ?? true), String(answer),
  ].join("|");
}
