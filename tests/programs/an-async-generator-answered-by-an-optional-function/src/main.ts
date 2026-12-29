// An async generator answered by a function that may not be there -- an optional
// member, one of a union with `null`, one asked for with `?.` -- and then walked
// by two tasks. The function's type is a union, and what is handed on is still
// one generator with two holders. Every route yields a type of its own. The
// control, `an-async-generator-answered-by-an-optional-function-control`, has functions
// that are always there.

const log: string[] = [];

/** Both walks at once, and what each of them and the generator did in order. */
async function together(walks: Promise<void>[]): Promise<string> {
  for (const walk of walks) await walk;
  const said = log.join(" ");
  log.length = 0;
  return said;
}

interface Seen {
  seen: number;
}

async function* seenSteps(count: number): AsyncGenerator<Seen> {
  for (let i = 1; i <= count; i++) {
    log.push("runs " + i);
    await 0;
    yield { seen: i };
  }
}

async function pullSeen(who: string, from: AsyncGenerator<Seen>): Promise<void> {
  for await (const element of from) log.push(who + element.seen);
}

interface SeenMaker {
  make?: () => AsyncGenerator<Seen>;
}

/** Called as a function answering anything. */
function bySeenWider(maker: SeenMaker): Promise<string> {
  const wide: (() => unknown) | undefined = maker.make;
  if (!wide) return together([]);
  const from = wide();
  return together([
    pullSeen("a", from as AsyncGenerator<Seen>),
    pullSeen("b", from as AsyncGenerator<Seen>),
  ]);
}

export function seen(n: number): Promise<string> {
  return bySeenWider({ make: () => seenSteps(2 + (n & 1)) });
}

/** Holds what `make` answers as a `T`, and hands it to two walks. */
function twice<T>(
  make: (() => T) | undefined,
  use: (who: string, item: T) => Promise<void>,
): Promise<string> {
  if (!make) return together([]);
  const item = make();
  return together([use("a", item), use("b", item)]);
}

interface Maybe {
  maybe: number;
}

async function* maybeSteps(count: number): AsyncGenerator<Maybe> {
  for (let i = 1; i <= count; i++) {
    log.push("runs " + i);
    await 0;
    yield { maybe: i };
  }
}

async function pullMaybe(who: string, from: AsyncGenerator<Maybe>): Promise<void> {
  for await (const element of from) log.push(who + element.maybe);
}

interface MaybeMaker {
  make?: () => AsyncGenerator<Maybe>;
}

export function maybe(n: number): Promise<string> {
  const maker: MaybeMaker = { make: () => maybeSteps(2 + (n & 1)) };
  return twice(maker.make, pullMaybe);
}

interface Nullable {
  nullable: number;
}

async function* nullableSteps(count: number): AsyncGenerator<Nullable> {
  for (let i = 1; i <= count; i++) {
    log.push("runs " + i);
    await 0;
    yield { nullable: i };
  }
}

async function pullNullable(who: string, from: AsyncGenerator<Nullable>): Promise<void> {
  for await (const element of from) log.push(who + element.nullable);
}

interface NullableMaker {
  make: (() => AsyncGenerator<Nullable>) | null;
}

function twiceOrNull<T>(
  make: (() => T) | null,
  use: (who: string, item: T) => Promise<void>,
): Promise<string> {
  if (make === null) return together([]);
  const item = make();
  return together([use("a", item), use("b", item)]);
}

export function nullable(n: number): Promise<string> {
  const maker: NullableMaker = { make: () => nullableSteps(2 + (n & 1)) };
  return twiceOrNull(maker.make, pullNullable);
}

interface Asked {
  asked: number;
}

async function* askedSteps(count: number): AsyncGenerator<Asked> {
  for (let i = 1; i <= count; i++) {
    log.push("runs " + i);
    await 0;
    yield { asked: i };
  }
}

async function pullAsked(who: string, from: AsyncGenerator<Asked>): Promise<void> {
  for await (const element of from) log.push(who + element.asked);
}

interface AskedMaker {
  make?(count: number): AsyncGenerator<Asked>;
}

class Asks implements AskedMaker {
  make(count: number): AsyncGenerator<Asked> {
    return askedSteps(count);
  }
}

function byAsked(maker: AskedMaker, count: number): Promise<string> {
  const from = maker.make?.(count);
  if (!from) return together([]);
  const one = from;
  const other = from;
  return together([pullAsked("a", one), pullAsked("b", other)]);
}

export function asked(n: number): Promise<string> {
  return byAsked(new Asks(), 2 + (n & 1));
}

interface Once {
  once: number;
}

async function* onceSteps(count: number): AsyncGenerator<Once> {
  for (let i = 1; i <= count; i++) {
    log.push("runs " + i);
    await 0;
    yield { once: i };
  }
}

async function pullOnce(who: string, from: AsyncGenerator<Once>): Promise<void> {
  for await (const element of from) log.push(who + element.once);
}

interface OnceMaker {
  make?(count: number): AsyncGenerator<Once>;
}

class Makes implements OnceMaker {
  make(count: number): AsyncGenerator<Once> {
    return onceSteps(count);
  }
}

/** One walk, of a generator that may not be there. */
async function byOnce(maker: OnceMaker, count: number): Promise<string> {
  const from = maker.make?.(count);
  if (from) for await (const element of from) log.push("a" + element.once);
  return together([]);
}

export function once(n: number): Promise<string> {
  return byOnce(new Makes(), 2 + (n & 1));
}

interface Direct {
  direct: number;
}

async function* directSteps(count: number): AsyncGenerator<Direct> {
  for (let i = 1; i <= count; i++) {
    log.push("runs " + i);
    await 0;
    yield { direct: i };
  }
}

async function pullDirect(who: string, from: AsyncGenerator<Direct>): Promise<void> {
  for await (const element of from) log.push(who + element.direct);
}

interface DirectMaker {
  make?: () => AsyncGenerator<Direct>;
}

/** Asked whether it is there, and walked once for each call: no second holder. */
async function byDirect(maker: DirectMaker): Promise<string> {
  if (maker.make) for await (const element of maker.make()) log.push("a" + element.direct);
  if (maker.make !== undefined) await pullDirect("b", maker.make());
  return together([]);
}

export function direct(n: number): Promise<string> {
  return byDirect({ make: () => directSteps(2 + (n & 1)) });
}
