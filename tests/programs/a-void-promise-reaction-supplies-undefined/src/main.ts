function count(...args: unknown[]): number {
  return args.length * 100 + (args[0] === undefined ? 1 : 0);
}

export async function drive(): Promise<number> {
  const ready: Promise<void> = Promise.resolve();
  return await ready.then(count);
}

export async function numeric(n: number): Promise<number> {
  return await Promise.resolve(n).then(count);
}

export function explicit(): number {
  const callbacks: ((value?: unknown) => number)[] = [count];
  return callbacks[0](undefined);
}

export function zero(): number {
  const callbacks: (() => number)[] = [count];
  return callbacks[0]();
}

export async function caught(): Promise<number> {
  return await Promise.reject(undefined).catch(count);
}

async function rejectVoid(): Promise<void> {
  throw undefined;
}

export async function rejected(): Promise<number> {
  return await rejectVoid().then(count, count);
}

export async function finalized(): Promise<number> {
  let observed = -1;
  await Promise.resolve().finally((...args: unknown[]): void => {
    observed = args.length;
  });
  return observed;
}
