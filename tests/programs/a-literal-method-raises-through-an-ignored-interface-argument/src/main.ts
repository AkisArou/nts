interface ShortStepper {
  offset: number;
  next(value?: number): number;
}

function shortStepper(offset: number): ShortStepper {
  let calls = 0;
  return {
    offset,
    next(): number {
      calls++;
      if (this.offset > 0) throw new RangeError("step");
      return this.offset + calls;
    },
  };
}

interface FullStepper {
  offset: number;
  take(value?: number): number;
}

function fullStepper(offset: number): FullStepper {
  let calls = 0;
  return {
    offset,
    take(value?: number): number {
      calls++;
      return this.offset + calls + (value ?? 0);
    },
  };
}

export function ignored(input: number): number {
  const step = shortStepper(input);
  let evaluated = 0;
  let first: number;
  try { first = step.next(++evaluated); }
  catch (e) { return e instanceof RangeError ? evaluated : -1; }
  const second = step.next();
  return first * 100 + second + evaluated;
}

export function consumed(input: number): number {
  const step = fullStepper(input);
  let evaluated = 0;
  const first = step.take(++evaluated);
  const second = step.take();
  return first * 100 + second + evaluated;
}
