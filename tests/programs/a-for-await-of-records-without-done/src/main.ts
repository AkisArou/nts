class MissingDone {
  [Symbol.iterator]() {
    let count = 0;
    return {
      next() {
        count++;
        if (count < 3) return { value: Promise.resolve(count) };
        return { value: undefined, done: true };
      },
    };
  }
}

class ExplicitDone {
  [Symbol.iterator]() {
    let count = 0;
    return {
      next() {
        count++;
        if (count < 3) return { value: Promise.resolve(count), done: false as const };
        return { value: undefined, done: true as const };
      },
    };
  }
}

export async function missing(n: number): Promise<string> {
  const seen: string[] = [];
  for await (const value of new MissingDone()) {
    const read: unknown = value;
    seen.push(typeof read + "=" + String(read));
  }
  return seen.join(",") + ":" + (n & 7);
}

export async function explicit(n: number): Promise<string> {
  const seen: string[] = [];
  for await (const value of new ExplicitDone()) {
    const read: unknown = value;
    seen.push(typeof read + "=" + String(read));
  }
  return seen.join(",") + ":" + (n & 7);
}
