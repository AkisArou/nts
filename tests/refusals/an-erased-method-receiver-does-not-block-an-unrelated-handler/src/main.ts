// expect: emit-c --napi -> calls exports.run() === "caught"
// control: exports.control() === "ready"
//
// The two getters return different concrete layouts, so the signal read is
// held erased. The optional-method site still names Signal's method
// contract. Its refusal must not disable dispatch in the unrelated handler.
interface Signal {
  tag: number;
  throwIfAborted?(): void;
}

class First implements Signal {
  tag = 1;
  throwIfAborted(): void {}
}

class Second implements Signal {
  tag = 2;
  marker = "second";
  throwIfAborted(): void {}
}

interface Options {
  readonly signal: Signal;
}

class FirstOptions {
  get signal(): First { return new First(); }
}

class SecondOptions {
  get signal(): Second { return new Second(); }
}

function options(n: number): Options {
  if (n > 0) return new FirstOptions();
  return new SecondOptions();
}

export function prepare(n: number) {
  const opts = options(n);
  return async function* () {
    const signal = opts.signal;
    signal?.throwIfAborted!();
    yield signal.tag;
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
