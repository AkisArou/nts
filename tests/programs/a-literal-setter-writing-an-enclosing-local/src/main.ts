// The setter writes the enclosing function's cell. The explicit method
// control is a-literal-method-writing-an-enclosing-local-is-a-closure.

export function afterSetter(n: number): number {
  let value = 0;
  const hook = {
    set next(next: number) {
      value = next;
    },
  };
  hook.next = n;
  return value;
}

export function sharedWithReader(n: number): number {
  let value = n;
  const read = (): number => value;
  const hook = {
    offset: 3,
    set next(next: number) {
      value = next + this.offset;
    },
    get next(): number {
      return value + this.offset;
    },
    advance(): void {
      value += this.offset;
    },
  };
  hook.next += 1;
  hook.advance();
  return read() + hook.next + Object.keys(hook).length;
}

function makeHook(seed: number) {
  let value = seed;
  return {
    set next(next: number) {
      value = next + seed;
    },
    get next(): number {
      return value;
    },
  };
}

export function afterReturning(n: number): number {
  const left = makeHook(n);
  const right = makeHook(2);
  left.next = 4;
  return left.next + 2 * right.next;
}

export function writeBeforeThrow(n: number): number {
  let value = 0;
  const hook = {
    set next(next: number) {
      value = next;
      throw new Error("after the write");
    },
  };
  try {
    hook.next = n;
  } catch {
    return value;
  }
  return -1;
}

export function forwardRead(n: number): number {
  const hook = {
    get next(): number {
      return value;
    },
  };
  if (n === 0) {
    try {
      return hook.next;
    } catch {
      return 100;
    }
  }
  let value = n;
  return hook.next;
}
