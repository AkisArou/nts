// Each unfinished input owns a waiter that holds the state, and the state
// holds the input. The settled arm runs the same jobs and breaks those edges.
export function work(n: number): number {
  const input = new Promise<number>((resolve) => {
    if (n >= 0) {
      resolve(n);
    }
  });
  const inputs: Promise<number>[] = [input];
  void Promise.all(inputs);
  void Promise.all([input, n] as const);
  return n;
}
