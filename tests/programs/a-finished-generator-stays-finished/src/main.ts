// A generator that finished, or was closed, stays finished: stepping or
// walking it again never runs its `finally` a second time, and closing one
// that never started runs nothing. Closing marks the state it was suspended
// at, and that mark must not be the finished state: closed at its first
// `yield` it was, so `next()` dispatched back into the `finally`. The control,
// `a-generator-run-to-its-end`, runs each generator once to its end.
//
// Each count stops at 8: the generated cases pass n up to 2^53 - 1, and every
// behaviour shows within a few rounds. Zero, negative and NaN keep their meaning.

let finals = 0;

function* guarded(): Generator<number> {
  try {
    yield 1;
  } finally {
    finals += 1;
  }
}

/** Run to its end, then stepped again: done, and its `finally` ran once. */
export function steppedAfterItsEnd(n: number): number {
  const count = Math.min(n, 8);
  finals = 0;
  let done = 0;
  for (let i = 0; i < count; i++) {
    const walked = guarded();
    for (const _ of walked) {
      // to its end
    }
    if (walked.next().done) done += 1;
  }
  return finals * 1000 + done;
}

/** Left at its first `yield`, then stepped and walked again. */
export function steppedAfterABreak(n: number): number {
  const count = Math.min(n, 8);
  finals = 0;
  let done = 0;
  let again = 0;
  for (let i = 0; i < count; i++) {
    const left = guarded();
    for (const _ of left) break;
    if (left.next().done) done += 1;
    for (const _ of left) again += 1;
  }
  return finals * 1000 + done * 10 + again;
}

/** Closed before it started: done, and no `finally` ran. */
export function closedBeforeItStarted(n: number): number {
  const count = Math.min(n, 8);
  finals = 0;
  let done = 0;
  for (let i = 0; i < count; i++) {
    const unstarted = guarded();
    if (unstarted.return(undefined).done && unstarted.next().done) done += 1;
  }
  return finals * 1000 + done;
}

/** Closed twice: its `finally` ran once. */
export function closedTwice(n: number): number {
  const count = Math.min(n, 8);
  finals = 0;
  let done = 0;
  for (let i = 0; i < count; i++) {
    const twice = guarded();
    twice.next();
    if (twice.return(undefined).done && twice.return(undefined).done) done += 1;
  }
  return finals * 1000 + done;
}
