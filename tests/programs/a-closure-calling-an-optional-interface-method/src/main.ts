// #866. The control calls the same method through its concrete class.
interface Signal {
  aborted: boolean;
  throwIfAborted?(value: number): number;
}

class Quiet {
  aborted = false;
  throwIfAborted(value: number): number { return value + 1; }
}

class Throwing extends Quiet {
  override throwIfAborted(value: number): number {
    if (this.aborted) throw new RangeError("aborted");
    return super.throwIfAborted(value);
  }
}

class Missing {
  aborted = false;
}

function signal(n: number): Signal {
  if ((n & 3) === 0) return new Quiet();
  if ((n & 3) === 3) return new Missing();
  const result = new Throwing();
  result.aborted = (n & 3) === 1;
  return result;
}

function attempt(run: () => number): number {
  try {
    return run();
  } catch (error) {
    if (error instanceof RangeError) return -1;
    if (error instanceof TypeError) return -2;
    return -3;
  }
}

function call(s: Signal, n: number): number {
  return s.throwIfAborted!(n);
}

export function throughClosure(n: number): number {
  const s = signal(n);
  return attempt(() => call(s, n));
}

export function specializedMissing(n: number): number {
  return attempt(() => call(new Missing(), n));
}

class PresentChild extends Missing {
  throwIfAborted(value: number): number { return value + 7; }
}

function possiblyPresent(n: number): Missing {
  if (n < 0) return new Missing();
  return new PresentChild();
}

export function throughMissingBase(n: number): number {
  const s = possiblyPresent(n);
  return attempt(() => call(s, n));
}

class ArgumentTrace {
  count = 0;
  record(): number {
    this.count++;
    return this.count;
  }
}

function callOptionalReceiver(s: Signal | undefined, trace: ArgumentTrace): number {
  return s?.throwIfAborted!(trace.record()) ?? 0;
}

export function optionalReceiver(n: number): string {
  const trace = new ArgumentTrace();
  const s = (n & 7) === 4 ? undefined : signal(n);
  const outcome = attempt(() => callOptionalReceiver(s, trace));
  return outcome + ":" + trace.count;
}

function makeTransform(s: Signal | undefined, n: number) {
  return async function* () {
    yield s?.throwIfAborted!(n) ?? 0;
  };
}

export async function resumed(n: number): Promise<number> {
  const s = (n & 7) === 4 ? undefined : signal(n);
  const transform = makeTransform(s, n);
  const steps = transform();
  try {
    const result = await steps.next();
    return result.done ? -4 : result.value;
  } catch (error) {
    if (error instanceof RangeError) return -1;
    if (error instanceof TypeError) return -2;
    return -3;
  }
}
