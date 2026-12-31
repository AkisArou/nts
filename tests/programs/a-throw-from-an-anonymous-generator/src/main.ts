// **A step of a generator a `function*` expression makes tests for its throw.**
//
// Such a generator is a closure: no symbol names its body, so the step was
// lowered as one that cannot throw. The body recorded its exception and
// returned, and the code after the walk ran before anything saw it. Inside a
// `try` the walk was refused instead. Each trace ends in `after` only where the
// walk finished.
//
//   declared     the control: the same body as a `function*` declaration
//   walked       `for...of` in a function called inside a `try`
//   matched      a pattern's step, before the element it would bind
//   gathered     a rest, whose last step throws
//   guarded      `for...of` inside the `try` itself, over a parameter
//   stepped      `next()`
//   below        the body calls the function that throws
//   closed       a throw in the walk closes the generator, once
let trace = "";

function say(text: string): void {
  trace += `${text} `;
}

function finish(): string {
  const said = trace;
  trace = "";
  return said;
}

function attempt(walk: () => void): string {
  try {
    walk();
    say("quiet");
  } catch (error) {
    say(error instanceof RangeError ? "RangeError" : "other");
  }
  return finish();
}

function limit(n: number): number {
  if (n > 2) throw new RangeError("limit");
  return n;
}

function* declaredUpTo(n: number): Generator<number, void, unknown> {
  yield 1;
  if (n > 1) throw new RangeError("declared");
  yield 2;
}

const upTo = function* (n: number): Generator<number, void, unknown> {
  yield 1;
  if (n > 1) throw new RangeError("anonymous");
  yield 2;
};

const limited = function* (n: number): Generator<number, void, unknown> {
  yield limit(n);
  yield limit(n + 1);
};

const closing = function* (): Generator<number, void, unknown> {
  try {
    yield 1;
    yield 2;
  } finally {
    say("closed");
  }
};

function walk(values: Generator<number, void, unknown>): void {
  for (const value of values) say(`v${value}`);
  say("after");
}

export function declared(n: number): string {
  return attempt(() => {
    for (const value of declaredUpTo(n)) say(`v${value}`);
    say("after");
  });
}

export function walked(n: number): string {
  return attempt(() => {
    walk(upTo(n));
  });
}

export function matched(n: number): string {
  return attempt(() => {
    const [a, b] = upTo(n);
    say(`${a}/${b} after`);
  });
}

export function gathered(n: number): string {
  return attempt(() => {
    const [a, ...others] = upTo(n);
    say(`${a}/${others.length} after`);
  });
}

export function guarded(n: number): string {
  const over = (values: Generator<number, void, unknown>): void => {
    try {
      for (const value of values) say(`v${value}`);
      say("after");
    } catch (error) {
      say(error instanceof RangeError ? "caught" : "other");
    }
  };
  over(upTo(n));
  over(declaredUpTo(n));
  return finish();
}

export function stepped(n: number): string {
  return attempt(() => {
    const values = upTo(n);
    say(String(values.next().done));
    say(String(values.next().done));
    say("after");
  });
}

export function below(n: number): string {
  return attempt(() => {
    walk(limited(n));
  });
}

export function closed(n: number): string {
  return attempt(() => {
    for (const value of closing()) say(`v${limit(n + value)}`);
    say("after");
  });
}
