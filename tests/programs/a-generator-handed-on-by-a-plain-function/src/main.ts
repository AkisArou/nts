// A function that does nothing with a generator but hand it on, given one made
// at the call or by its own default. It was copied for the frame it was given, as
// a function is for a closure, with a parameter of one type and a body of another,
// and the program was refused as invalid HIR. The control,
// `a-generator-handed-on-by-a-plain-function-control`, hands it on from an `async` function.

async function* counted(count: number): AsyncGenerator<number> {
  for (let i = 1; i <= count; i++) yield i;
}

function* spelled(count: number): Generator<string> {
  for (let i = 1; i <= count; i++) yield "s" + i;
}

async function joined(who: string, from: AsyncGenerator<number>): Promise<string> {
  let said = who;
  for await (const element of from) said += " " + element;
  return said;
}

function spelling(from: Generator<string>): string {
  let said = "";
  for (const element of from) said += " " + element;
  return said;
}

function handOn(from: AsyncGenerator<number>, who: string): Promise<string> {
  return joined(who, from);
}

function handOnDefault(who: string, from: AsyncGenerator<number> = counted(3)): Promise<string> {
  return joined(who, from);
}

function handOnSpelled(from: Generator<string> = spelled(2)): string {
  return spelling(from);
}

export function given(n: number): Promise<string> {
  return handOn(counted(1 + (n & 3)), "given");
}

export async function defaulted(n: number): Promise<string> {
  return (await handOnDefault("default")) + " " + (await handOnDefault("own", counted(1 + (n & 3))));
}

export async function synchronous(n: number): Promise<string> {
  return (await handOnSpelled()) + (await handOnSpelled(spelled(1 + (n & 3))));
}
