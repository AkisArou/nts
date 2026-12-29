// An async generator walked by two at once, where the program holds it as
// something other than an `AsyncGenerator<…>`: as a type parameter, as what a
// function answers, as an interface's member or as `unknown`. Each step waits
// its turn all the same. Every route yields a type of its own, so nothing else
// here asks more of its generator than a walk. The control,
// `an-async-generator-held-as-another-type-control`, writes the class itself in
// the one place each route here does not.

const log: string[] = [];

/** Both walks at once, and what each of them and the generator did in order. */
async function together(walks: Promise<void>[]): Promise<string> {
  for (const walk of walks) await walk;
  const said = log.join(" ");
  log.length = 0;
  return said;
}

interface Passed {
  passed: number;
}

async function* passedSteps(count: number): AsyncGenerator<Passed> {
  for (let i = 1; i <= count; i++) {
    log.push("runs " + i);
    await 0;
    yield { passed: i };
  }
}

async function pullPassed(who: string, from: AsyncGenerator<Passed>): Promise<void> {
  for await (const element of from) log.push(who + element.passed);
}

function bothPassed<T>(from: T, walk: (from: T, who: string) => Promise<void>): Promise<void>[] {
  return [walk(from, "a"), walk(from, "b")];
}

export function byPassed(n: number): Promise<string> {
  return together(bothPassed(passedSteps(2 + (n & 1)), (from, who) => pullPassed(who, from)));
}

interface Method {
  method: number;
}

async function* methodSteps(count: number): AsyncGenerator<Method> {
  for (let i = 1; i <= count; i++) {
    log.push("runs " + i);
    await 0;
    yield { method: i };
  }
}

async function pullMethod(who: string, from: AsyncGenerator<Method>): Promise<void> {
  for await (const element of from) log.push(who + element.method);
}

class Shelf<T> {
  put(all: T[], from: T): void {
    all.push(from, from);
  }
}

export function byMethod(n: number): Promise<string> {
  const all: AsyncGenerator<Method>[] = [];
  new Shelf<AsyncGenerator<Method>>().put(all, methodSteps(2 + (n & 1)));
  return together([pullMethod("a", all[0]!), pullMethod("b", all[1]!)]);
}

interface Field {
  field: number;
}

async function* fieldSteps(count: number): AsyncGenerator<Field> {
  for (let i = 1; i <= count; i++) {
    log.push("runs " + i);
    await 0;
    yield { field: i };
  }
}

async function pullField(who: string, from: AsyncGenerator<Field>): Promise<void> {
  for await (const element of from) log.push(who + element.field);
}

class Box<T> {
  held: T;
  constructor(held: T) {
    this.held = held;
  }
}

export function byField(n: number): Promise<string> {
  const box = new Box(fieldSteps(2 + (n & 1)));
  return together([pullField("a", box.held), pullField("b", box.held)]);
}

interface Property {
  property: number;
}

async function* propertySteps(count: number): AsyncGenerator<Property> {
  for (let i = 1; i <= count; i++) {
    log.push("runs " + i);
    await 0;
    yield { property: i };
  }
}

async function pullProperty(who: string, from: AsyncGenerator<Property>): Promise<void> {
  for await (const element of from) log.push(who + element.property);
}

class Holder {
  constructor(readonly held: AsyncGenerator<Property>) {}
}

export function byProperty(n: number): Promise<string> {
  const holder = new Holder(propertySteps(2 + (n & 1)));
  return together([pullProperty("a", holder.held), pullProperty("b", holder.held)]);
}

interface Answer {
  answer: number;
}

async function* answerSteps(count: number): AsyncGenerator<Answer> {
  for (let i = 1; i <= count; i++) {
    log.push("runs " + i);
    await 0;
    yield { answer: i };
  }
}

async function pullAnswer(who: string, from: AsyncGenerator<Answer>): Promise<void> {
  for await (const element of from) log.push(who + element.answer);
}

function twiceAnswer<T>(make: () => T, walk: (from: T, who: string) => Promise<void>): Promise<void>[] {
  const made = make();
  return [walk(made, "a"), walk(made, "b")];
}

export function byAnswer(n: number): Promise<string> {
  return together(twiceAnswer(() => answerSteps(2 + (n & 1)), (from, who) => pullAnswer(who, from)));
}

interface Named {
  named: number;
}

async function* namedSteps(count: number): AsyncGenerator<Named> {
  for (let i = 1; i <= count; i++) {
    log.push("runs " + i);
    await 0;
    yield { named: i };
  }
}

async function pullNamed(who: string, from: AsyncGenerator<Named>): Promise<void> {
  for await (const element of from) log.push(who + element.named);
}

function twiceNamed<T>(make: (count: number) => T, count: number, walk: (from: T, who: string) => Promise<void>): Promise<void>[] {
  const made = make(count);
  return [walk(made, "a"), walk(made, "b")];
}

export function byNamed(n: number): Promise<string> {
  return together(twiceNamed(namedSteps, 2 + (n & 1), (from, who) => pullNamed(who, from)));
}

interface Member {
  member: number;
}

async function* memberSteps(count: number): AsyncGenerator<Member> {
  for (let i = 1; i <= count; i++) {
    log.push("runs " + i);
    await 0;
    yield { member: i };
  }
}

async function pullMember(who: string, from: AsyncGenerator<Member>): Promise<void> {
  for await (const element of from) log.push(who + element.member);
}

function twiceMember<T>(source: { make: () => T }, walk: (from: T, who: string) => Promise<void>): Promise<void>[] {
  const made = source.make();
  return [walk(made, "a"), walk(made, "b")];
}

export function byMember(n: number): Promise<string> {
  return together(twiceMember({ make: () => memberSteps(2 + (n & 1)) }, (from, who) => pullMember(who, from)));
}

interface Nested {
  nested: number;
}

async function* nestedSteps(count: number): AsyncGenerator<Nested> {
  for (let i = 1; i <= count; i++) {
    log.push("runs " + i);
    await 0;
    yield { nested: i };
  }
}

async function pullNested(who: string, from: AsyncGenerator<Nested>): Promise<void> {
  for await (const element of from) log.push(who + element.nested);
}

function twiceNested<T>(make: () => () => T, walk: (from: T, who: string) => Promise<void>): Promise<void>[] {
  const made = make()();
  return [walk(made, "a"), walk(made, "b")];
}

export function byNested(n: number): Promise<string> {
  return together(twiceNested(() => () => nestedSteps(2 + (n & 1)), (from, who) => pullNested(who, from)));
}

interface Overload {
  overload: number;
}

async function* overloadSteps(count: number): AsyncGenerator<Overload> {
  for (let i = 1; i <= count; i++) {
    log.push("runs " + i);
    await 0;
    yield { overload: i };
  }
}

async function pullOverload(who: string, from: AsyncGenerator<Overload>): Promise<void> {
  for await (const element of from) log.push(who + element.overload);
}

function choose(count: number): AsyncGenerator<Overload>;
function choose(count: string): unknown;
function choose(count: number | string): AsyncGenerator<Overload> {
  return overloadSteps(typeof count === "string" ? count.length : count);
}

export function byOverload(n: number): Promise<string> {
  const chosen = choose("xxx".slice(n & 1));
  return together([pullOverload("a", chosen as AsyncGenerator<Overload>), pullOverload("b", chosen as AsyncGenerator<Overload>)]);
}

interface Unknown {
  unknown: number;
}

async function* unknownSteps(count: number): AsyncGenerator<Unknown> {
  for (let i = 1; i <= count; i++) {
    log.push("runs " + i);
    await 0;
    yield { unknown: i };
  }
}

async function pullUnknown(who: string, from: AsyncGenerator<Unknown>): Promise<void> {
  for await (const element of from) log.push(who + element.unknown);
}

function twiceUnknown(make: () => unknown): Promise<void>[] {
  const made = make();
  return [pullUnknown("a", made as AsyncGenerator<Unknown>), pullUnknown("b", made as AsyncGenerator<Unknown>)];
}

export function byUnknown(n: number): Promise<string> {
  return together(twiceUnknown(() => unknownSteps(2 + (n & 1))));
}

interface Walked {
  walked: number;
}

async function* walkedSteps(count: number): AsyncGenerator<Walked> {
  for (let i = 1; i <= count; i++) {
    log.push("runs " + i);
    await 0;
    yield { walked: i };
  }
}

async function eachWalked<T extends AsyncGenerator<Walked>>(who: string, from: T): Promise<void> {
  for await (const element of from) log.push(who + element.walked);
}

function twiceWalked<T extends AsyncGenerator<Walked>>(make: () => T): Promise<void>[] {
  const made = make();
  return [eachWalked("a", made), eachWalked("b", made)];
}

export function byWalked(n: number): Promise<string> {
  return together(twiceWalked(() => walkedSteps(2 + (n & 1))));
}
