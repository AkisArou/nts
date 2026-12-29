// Two tasks walking one async generator, which answers them in turn: handed on
// again by a loop's second pass, after the branch that handed it on, from inside
// a closure and beside it, across an `await`, and through a function value whose
// own parameter is wider than its type says. Every route yields a type of its
// own, so nothing else here asks more of its generator than a walk. The control,
// `an-async-generator-walked-by-two-tasks-control`, makes a generator per walk.

const log: string[] = [];

async function tick(): Promise<void> {}

/** Both walks at once, and what each of them and the generator did in order. */
async function together(walks: Promise<void>[]): Promise<string> {
  for (const walk of walks) await walk;
  const said = log.join(" ");
  log.length = 0;
  return said;
}

interface Looped {
  looped: number;
}

async function* loopedSteps(count: number): AsyncGenerator<Looped> {
  for (let i = 1; i <= count; i++) {
    log.push("runs " + i);
    await 0;
    yield { looped: i };
  }
}

async function pullLooped(who: string, from: AsyncGenerator<Looped>): Promise<void> {
  for await (const element of from) log.push(who + element.looped);
}

export async function byLooped(n: number): Promise<string> {
  const walks: Promise<void>[] = [];
  const from = loopedSteps(2 + (n & 1));
  for (let i = 0; i < 2; i++) {
    walks.push(pullLooped("walk" + i + " ", from));
  }
  return together(walks);
}

interface Joined {
  joined: number;
}

async function* joinedSteps(count: number): AsyncGenerator<Joined> {
  for (let i = 1; i <= count; i++) {
    log.push("runs " + i);
    await 0;
    yield { joined: i };
  }
}

async function pullJoined(who: string, from: AsyncGenerator<Joined>): Promise<void> {
  for await (const element of from) log.push(who + element.joined);
}

export async function byJoined(n: number): Promise<string> {
  const walks: Promise<void>[] = [];
  const from = joinedSteps(2 + (n & 1));
  if (n >= 0) {
    walks.push(pullJoined("a", from));
  }
  for await (const element of from) log.push("b" + element.joined);
  return together(walks);
}

interface Captured {
  captured: number;
}

async function* capturedSteps(count: number): AsyncGenerator<Captured> {
  for (let i = 1; i <= count; i++) {
    log.push("runs " + i);
    await 0;
    yield { captured: i };
  }
}

async function pullCaptured(who: string, from: AsyncGenerator<Captured>): Promise<void> {
  for await (const element of from) log.push(who + element.captured);
}

export async function byCaptured(n: number): Promise<string> {
  const from = capturedSteps(2 + (n & 1));
  const inside = async (): Promise<void> => {
    for await (const element of from) log.push("a" + element.captured);
  };
  const walk = inside();
  for await (const element of from) log.push("b" + element.captured);
  return together([walk]);
}

interface Awaited {
  awaited: number;
}

async function* awaitedSteps(count: number): AsyncGenerator<Awaited> {
  for (let i = 1; i <= count; i++) {
    log.push("runs " + i);
    await 0;
    yield { awaited: i };
  }
}

async function pullAwaited(who: string, from: AsyncGenerator<Awaited>): Promise<void> {
  for await (const element of from) log.push(who + element.awaited);
}

export async function byAwaited(n: number): Promise<string> {
  const from = awaitedSteps(2 + (n & 1));
  const walk = pullAwaited("a", from);
  await tick();
  await tick();
  for await (const element of from) log.push("b" + element.awaited);
  return together([walk]);
}

interface Valued {
  valued: number;
}

async function* valuedSteps(count: number): AsyncGenerator<Valued> {
  for (let i = 1; i <= count; i++) {
    log.push("runs " + i);
    await 0;
    yield { valued: i };
  }
}

async function pullValued(who: string, from: AsyncGenerator<Valued>): Promise<void> {
  for await (const element of from) log.push(who + element.valued);
}

const bothValued: (from: AsyncGenerator<Valued>) => Promise<void>[] = (from: unknown) => [
  pullValued("a", from as AsyncGenerator<Valued>),
  pullValued("b", from as AsyncGenerator<Valued>),
];

export async function byValued(n: number): Promise<string> {
  return together(bothValued(valuedSteps(2 + (n & 1))));
}

interface Called {
  called: number;
}

async function* calledSteps(count: number): AsyncGenerator<Called> {
  for (let i = 1; i <= count; i++) {
    log.push("runs " + i);
    await 0;
    yield { called: i };
  }
}

async function pullCalled(who: string, from: AsyncGenerator<Called>): Promise<void> {
  for await (const element of from) log.push(who + element.called);
}

function handCalled(n: number, to: (from: AsyncGenerator<Called>) => Promise<void>[]): Promise<void>[] {
  return to(calledSteps(2 + (n & 1)));
}

export async function byCalled(n: number): Promise<string> {
  return together(
    handCalled(n, (from: unknown) => [pullCalled("a", from as AsyncGenerator<Called>), pullCalled("b", from as AsyncGenerator<Called>)]),
  );
}
