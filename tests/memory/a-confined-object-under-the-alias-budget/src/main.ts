class Counter {
  count: number;
  step: number;

  constructor(step: number) {
    this.count = 0;
    this.step = step;
  }

  advance(): number {
    this.count = this.count + this.step;
    return this.count;
  }

  scaledBy(factor: number): number {
    return this.count * factor;
  }
}

export function scaled(step: number, times: number, factor: number): number {
  // Bounded: the differential sweeps this parameter through a pool holding
  // 2^31, 2^32 and 2^53, which are values worth testing and loop bounds that
  // finish on neither side. See `tests/programs/generators` for the whole reason.
  const bound = times > 65536 ? 65536 : times;
  const c = new Counter(step);
  for (let i = 0; i < bound; i++) {
    c.advance();
  }
  return c.scaledBy(factor);
}

export function twoCounters(a: number, b: number): number {
  const x = new Counter(a);
  const y = new Counter(b);
  x.advance();
  y.advance();
  y.advance();
  return x.count * 100 + y.count;
}

export function eitherOr(pick: number, step: number): number {
  const a = new Counter(step);
  const b = new Counter(step + 1);
  if (pick > 0) {
    return a.advance();
  }
  return b.advance();
}

export function makeCounter(step: number): Counter {
  return new Counter(step);
}

function bump(c: Counter, times: number): number {
  for (let i = 0; i < times; i++) {
    c.advance();
  }
  return c.count;
}

export function borrowChain(step: number, times: number): number {
  // Bounded because the differential sweeps this parameter through a pool that
  // contains 2^31, 2^32 and 2^53. Those are useful as *values* and useless as a
  // loop bound: neither node nor the compiled program finishes, both are killed
  // at twenty seconds, and the case is abandoned along with the rest of this
  // function's batch -- scored as neither agreement nor disagreement, so it
  // bought nothing but wall clock, five times over because five backend lanes
  // run the same examples. Clamped, the same case is checked instead.
  const bound = times > 65536 ? 65536 : times;
  const c = makeCounter(step);
  return bump(c, bound);
}

export function chain(times: number): number {
  // Bounded: the differential sweeps this parameter through a pool holding
  // 2^31, 2^32 and 2^53, which are values worth testing and loop bounds that
  // finish on neither side. See `tests/programs/generators` for the whole reason.
  const bound = times > 65536 ? 65536 : times;
  let c = makeCounter(1);
  for (let i = 0; i < bound; i++) {
    c = makeCounter(i);
    c.advance();
  }
  return c.count;
}

export function work(n: number): number {
  // Keep the other Counter receivers reachable in the closed executable.
  // The memory harness calls work(1), so it measures only borrowChain.
  if (n > 1) {
    return scaled(n, n, n) + twoCounters(n, n) + eitherOr(n, n) + eitherOr(-n, n) + chain(n);
  }
  return borrowChain(n, n);
}
