// An exported function that takes an async generator. Everything here walks one
// once, but a host that holds one can call `walk` with it twice, as a C or a Java
// caller of the library does, so it has to answer requests. The control,
// `an-async-generator-a-host-can-hand-in-control`, does not export `walk`.

//
// It can hold one inside something else too: `ofAPair` and `later` are here for
// the facts alone, since a call of either from here would be a second reason.

// expect-ir: all: no call.virtual in walk__resume
// expect-ir: all: no call.virtual in ofAPair__resume
// expect-ir: all: no call.virtual in later__resume

async function* counted(count: number): AsyncGenerator<number> {
  for (let i = 1; i <= count; i++) yield i;
}

export async function walk(from: AsyncGenerator<number>): Promise<number> {
  let total = 0;
  for await (const element of from) total += element;
  return total;
}

export function total(n: number): Promise<number> {
  return walk(counted(1 + (n & 7)));
}

interface Paired {
  paired: number;
}

export async function* paired(count: number): AsyncGenerator<Paired> {
  for (let i = 1; i <= count; i++) yield { paired: i };
}

export async function ofAPair(from: [AsyncGenerator<Paired>, number]): Promise<number> {
  let total = from[1];
  for await (const element of from[0]) total += element.paired;
  return total;
}

interface Promised {
  promised: number;
}

export async function* promised(count: number): AsyncGenerator<Promised> {
  for (let i = 1; i <= count; i++) yield { promised: i };
}

export async function later(from: Promise<AsyncGenerator<Promised>>): Promise<number> {
  let total = 0;
  for await (const element of await from) total += element.promised;
  return total;
}
