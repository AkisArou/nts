// expect: a `for...of` over a generator this site did not make, inside a walk whose close runs code
//
// The walk over `outer()` closes it when a throw leaves its body, and closing it runs its
// `finally` (#1857). The inner walk steps a generator that arrived through a variable, so the
// step dispatches at `Hierarchy::generator_slot`, whose resumption is the ordinary body: a
// `throw` from `failing` there ends the program, and `outer`'s `finally` never runs, where node
// logs `outer closed;caught midway`. Refused by name, as the same step inside a `try` is
// (`a-generator-that-arrived-from-elsewhere-stepped-inside-a-try`).
//
// A walk whose close runs nothing loses nothing to that throw, and is not refused: the control,
// `a-generator-run-to-its-end`'s `nestedOverOneMadeElsewhere` (test262 `for-of/nested.js`).

let log = "";

function* outer(): Generator<number> {
  try {
    yield 1;
    yield 2;
  } finally {
    log += "outer closed;";
  }
}

function* failing(): Generator<number> {
  yield 10;
  throw new Error("midway");
}

let made: Generator<number> = failing();

function walk(): number {
  let sum = 0;
  for (const o of outer()) {
    made = failing();
    for (const i of made) {
      sum += o + i;
    }
  }
  return sum;
}

export function closesTheOuterWalk(n: number): string {
  log = "";
  try {
    log += String(walk() + n);
  } catch (error) {
    log += "caught " + (error as Error).message;
  }
  return log;
}
