// `new Set` walks what it is given, and it is this program's only walk over the
// iterator inside a `try`: nothing else asks for a `next` that hands its throw
// back, so the `Set` has to.
//
// The control fills its `Set` from an array, which cannot throw.

class Steps implements Iterable<number> {
  private readonly limit: number;
  constructor(limit: number) {
    this.limit = limit;
  }
  [Symbol.iterator](): Iterator<number> {
    const limit = this.limit;
    let at = 0;
    return {
      next(): IteratorResult<number> {
        if (at === limit) throw new Error("step " + at);
        return { value: at++, done: false };
      },
    };
  }
}

export function filled(n: number): string {
  try {
    return String(new Set(new Steps(n > 5 ? 5 : n > 0 ? Math.floor(n) : 0)).size);
  } catch (error) {
    return error instanceof Error ? error.message : "?";
  }
}

export function control(n: number): string {
  try {
    return String(new Set([n, 1, n]).size);
  } catch (error) {
    return error instanceof Error ? error.message : "?";
  }
}
