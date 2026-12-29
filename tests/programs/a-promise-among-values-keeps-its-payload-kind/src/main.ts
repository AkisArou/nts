// `Promise.all` and `Promise.race` over an array that holds promises and
// values: which an element is, only the run says, and a promise found there
// answers with what it was settled with, of any kind.
//
// A promise of a boolean once held the number 0 or 1, and one of an absent
// reference held a null pointer with the present value's tag.
//
// The control has promises alone, all of one type.

class Box {
  n: number;
  constructor(n: number) {
    this.n = n;
  }
}

const show = (value: unknown): string => `${typeof value} ${String(value)}`;

export async function control(n: number): Promise<string> {
  const flags = await Promise.all([Promise.resolve(n > 1), Promise.resolve(n > 3)]);
  const first = await Promise.race([Promise.resolve(n > 2)]);
  const then = await Promise.resolve(n > 1).then((held) => !held);
  return `${flags.length} ${flags[0]} ${flags[1]} ${first} ${then}`;
}

export async function booleans(n: number): Promise<string> {
  const held: (string | Promise<boolean>)[] = [Promise.resolve(n > 2), "q"];
  const all = await Promise.all(held);
  return `${show(all[0])} ${show(all[1])} ${show(await Promise.race(held))}`;
}

/** Held as an integer. */
async function whole(n: number): Promise<number> {
  return n > 2 ? 3 : 4;
}

export async function numbers(n: number): Promise<string> {
  const held: (string | Promise<number>)[] = [whole(n), Promise.resolve(n / 2), "q"];
  const all = await Promise.all(held);
  return `${show(all[0])} ${show(all[1])} ${show(await Promise.race(held))}`;
}

export async function strings(n: number): Promise<string> {
  const held: (number | Promise<string>)[] = [Promise.resolve("s" + n), n];
  const all = await Promise.all(held);
  return `${show(all[0])} ${show(all[1])} ${show(await Promise.race(held))}`;
}

export async function bigints(n: number): Promise<string> {
  const held: (string | Promise<bigint>)[] = [Promise.resolve(BigInt(n | 0) * 10000000000000000001n), "q"];
  const all = await Promise.all(held);
  return `${show(all[0])} ${show(all[1])} ${show(await Promise.race(held))}`;
}

export async function objects(n: number): Promise<string> {
  const held: (string | Promise<Box>)[] = [Promise.resolve(new Box(n)), "q"];
  const all = await Promise.all(held);
  const [first] = all;
  const raced = await Promise.race(held);
  return `${typeof first === "object" ? first.n : first} ${typeof raced === "object" ? raced.n : raced}`;
}

async function nothing(): Promise<void> {}

export async function nothings(n: number): Promise<string> {
  const held: (string | Promise<void>)[] = [nothing(), "q" + n];
  const all = await Promise.all(held);
  return `${show(all[0])} ${show(all[1])} ${show(await Promise.race(held))}`;
}

async function perhaps(n: number): Promise<string | undefined> {
  return n > 2 ? "s" + n : undefined;
}

async function orNull(n: number): Promise<string | null> {
  return n > 2 ? "s" + n : null;
}

export async function undefineds(n: number): Promise<string> {
  const held: (number | Promise<string | undefined>)[] = [perhaps(n), n];
  const all = await Promise.all(held);
  return `${show(all[0])} ${show(all[1])} ${show(await Promise.race(held))}`;
}

export async function nulls(n: number): Promise<string> {
  const held: (number | Promise<string | null>)[] = [orNull(n), n];
  const all = await Promise.all(held);
  return `${show(all[0])} ${show(all[1])} ${show(await Promise.race(held))}`;
}

/** An executor's own `resolve`, and one a closure keeps. */
export async function executors(n: number): Promise<string> {
  let later: (value: string | undefined) => void = () => {};
  const made = new Promise<string | undefined>((resolve) => {
    resolve(n > 2 ? "now" : undefined);
  });
  const kept = new Promise<string | undefined>((resolve) => {
    later = (value) => resolve(value);
  });
  later(n > 1 ? "later" : undefined);
  const held: (number | Promise<string | undefined>)[] = [made, kept];
  const all = await Promise.all(held);
  return `${show(all[0])} ${show(all[1])}`;
}

/** A promise resolved with a promise takes what that one holds. */
export async function nested(n: number): Promise<string> {
  const inner = Promise.resolve(n > 2);
  const held: (string | Promise<boolean>)[] = [
    Promise.resolve(inner),
    new Promise<boolean>((resolve) => resolve(inner)),
    inner.then((value) => Promise.resolve(!value)),
  ];
  const all = await Promise.all(held);
  return `${show(all[0])} ${show(all[1])} ${show(all[2])}`;
}

/** Nothing states what the elements are. */
export async function unknowns(n: number): Promise<string> {
  const held: unknown[] = [Promise.resolve(n > 2), Promise.resolve(n), orNull(n), perhaps(n), n, null];
  const all = await Promise.all(held);
  return `${all.map((one) => show(one)).join()} ${show(await Promise.race(held))}`;
}

/** A promise of a boolean resolving a promise of `unknown`. */
export async function widened(n: number): Promise<string> {
  const made = new Promise<unknown>((resolve) => {
    resolve(Promise.resolve(n > 2));
  });
  return show(await made);
}

async function flagOf(v: boolean | Promise<boolean>): Promise<string> {
  const held: boolean | string = await v;
  return show(held);
}

async function numberOf(v: number | Promise<number>): Promise<string> {
  const held: number | string = await v;
  return show(held);
}

async function textOf(v: string | Promise<string>): Promise<string> {
  const held: string | number = await v;
  return show(held);
}

async function maybeOf(v: string | null | Promise<string | null>): Promise<string> {
  const held: string | number | null = await v;
  return show(held);
}

/** `await` of a value that may be a promise, read through a union. */
export async function awaited(n: number): Promise<string> {
  const flags = `${await flagOf(Promise.resolve(n > 2))} ${await flagOf(n > 2)}`;
  const numbers = `${await numberOf(whole(n))} ${await numberOf(n / 2)}`;
  const texts = `${await textOf(Promise.resolve("s" + n))} ${await textOf("q")}`;
  const maybes = `${await maybeOf(orNull(n))} ${await maybeOf(null)}`;
  return `${flags} ${numbers} ${texts} ${maybes}`;
}

/** `await` of a promise a cast says nothing about. */
export async function cast(n: number): Promise<string> {
  const text: unknown = await (orNull(n) as Promise<unknown>);
  const held: unknown = perhaps(n);
  const flag: unknown = await (Promise.resolve(n > 2) as Promise<unknown>);
  return `${show(text)} ${show(await held)} ${show(flag)}`;
}
