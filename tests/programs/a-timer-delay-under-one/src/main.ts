// A delay under one millisecond, `NaN` or one past 2^31 - 1 is one
// millisecond, by node's rule, so equal timers fire in the order they were
// made.
//
// The control asks for whole delays that differ.

async function order(delays: (number | undefined)[]): Promise<string> {
  const fired: string[] = [];
  await new Promise<void>((resolve) => {
    for (const [at, delay] of delays.entries()) {
      setTimeout(() => {
        fired.push(`${at}`);
        if (fired.length === delays.length) resolve();
      }, delay);
    }
  });
  return fired.join(" ");
}

export async function control(n: number): Promise<string> {
  const some = Math.abs(Math.trunc(n)) % 3;
  return await order([some + 30, some + 20, some + 10]);
}

export async function underOne(n: number): Promise<string> {
  const none = 0 * n;
  return await order([1, none, -5, NaN, undefined, 0.5, 1, 2 ** 31]);
}
