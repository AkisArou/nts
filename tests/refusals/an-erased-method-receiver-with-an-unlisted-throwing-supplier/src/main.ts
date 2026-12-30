// expect: a closure in `prepare` calls `throwIfAborted`, whose own `throw` cannot be carried: an optional method whose receiver is outside its checked dispatch family
// control: exports.control() === "ready"
//
// The second getter supplies a receiver outside Signal's dispatch family.
// Its same-named method invokes the handler it captures.
interface Signal {
  tag: number;
  throwIfAborted?(): void;
}

class First implements Signal {
  tag = 1;
  throwIfAborted(): void {}
}

class ForeignSignal {
  marker = "foreign";
  private readonly callback: () => void;
  constructor(callback: () => void) {
    this.callback = callback;
  }
  throwIfAborted(): void { this.callback(); }
}

interface Options {
  readonly signal: Signal;
}

class FirstOptions {
  get signal(): First { return new First(); }
}

class SecondOptions {
  get signal(): ForeignSignal {
    return new ForeignSignal(() => { throw new RangeError("unlisted"); });
  }
}

function options(n: number): Options {
  if (n > 0) return new FirstOptions();
  return new SecondOptions() as any as Options;
}

export function prepare(n: number) {
  const opts = options(n);
  return async function* () {
    const signal = opts.signal as any as Signal;
    signal?.throwIfAborted!();
    yield signal.tag;
  };
}

export function prepareOptional(n: number) {
  const opts = options(n);
  return async function* () {
    const signal = opts.signal as any as Signal | undefined;
    signal?.throwIfAborted!();
    yield signal?.tag ?? 0;
  };
}

function invoke(callback: () => void): string {
  try {
    callback();
    return "returned";
  } catch {
    return "caught";
  }
}

export function run(): string {
  return invoke(() => { throw new Error("test"); });
}

export function control(): string {
  return "ready";
}
