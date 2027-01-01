// **An element stored where any value goes keeps which absence it is.**
//
// A `string | null` a walk hands out is a null pointer, and an `unknown` place
// holds a tag instead: the store has to say what the pointer stands for. The
// place's type does not say, and an element has no expression of its own to ask,
// so the store said nothing and the place held a string that was not there.
//
//   annotated  the control: collected from a source that declares its elements
//   collected  `Array.from` of a source that declares nothing
//   inserted   `new Set` of it
//   objects    both, of objects
//   absent     both, of `string | undefined`
//   widened    `unknown` asked for over a source and a generator that declare
//   delegated  `yield*` of each, in a generator of `unknown`
//   assigned   a loop over each into a variable and a field of `unknown`
//   mapped     a mapper whose parameter is `unknown`
//   listed     an array, a tuple and a `Map`'s values, by a loop, a copy,
//              `new Set` and `yield*`
//   awaited    the control: `for await` into a name, whose type says
//   settled    `for await` over promises into a variable and a field, where the
//              promise's own type is silent about what it settles with
//   handed     `yield*` of promises, `yield` of one, and `yield*` of an async
//              generator, in an async generator of `unknown`
function word(value: unknown): string {
  if (value === null) return "null";
  if (value === undefined) return "undefined";
  return typeof value === "object" ? "object" : String(value);
}
function orNull(at: number): string | null {
  return at % 2 === 1 ? "one" : null;
}
function orUndefined(at: number): string | undefined {
  return at % 2 === 1 ? "one" : undefined;
}

class Declared implements Iterable<string | null> {
  [Symbol.iterator](): Iterator<string | null, any, "declared" | undefined> {
    let at = 0;
    return {
      next() {
        at++;
        return { value: orNull(at), done: at > 3 };
      },
    };
  }
}

class Undeclared {
  [Symbol.iterator]() {
    let at = 0;
    return {
      next() {
        at++;
        if (at < 4) return { value: orNull(at), done: false as const };
        return { value: undefined, done: true as const };
      },
    };
  }
}

function* made(): Generator<string | null> {
  yield "one";
  yield null;
}

export function annotated(n: number): string {
  let text = "";
  for (const value of Array.from(new Declared())) text += `${word(value)} `;
  for (const value of new Set(new Declared())) text += `${word(value)} `;
  return `${text}${n}`;
}

export function collected(n: number): string {
  let text = "";
  let length = n;
  for (const value of Array.from(new Undeclared())) {
    text += `${word(value)} `;
    if (value !== null && value !== undefined) length += value.length;
  }
  return `${text}${length}`;
}

export function inserted(n: number): string {
  let text = "";
  let length = n;
  const members = new Set(new Undeclared());
  for (const value of members) {
    text += `${word(value)} `;
    if (value !== null && value !== undefined) length += value.length;
  }
  return `${text}${members.size} ${members.has("one")} ${length}`;
}

interface Point {
  x: number;
}
function orNoPoint(at: number): Point | null {
  return at % 2 === 1 ? { x: at } : null;
}

class Objects {
  [Symbol.iterator]() {
    let at = 0;
    return {
      next() {
        at++;
        if (at < 4) return { value: orNoPoint(at), done: false as const };
        return { value: undefined, done: true as const };
      },
    };
  }
}

export function objects(n: number): string {
  let text = "";
  let sum = n;
  for (const value of Array.from(new Objects())) {
    text += `${word(value)} `;
    if (value) sum += value.x;
  }
  for (const value of new Set(new Objects())) {
    text += `${word(value)} `;
    if (value) sum += value.x;
  }
  return `${text}${sum}`;
}

class Missing {
  [Symbol.iterator]() {
    let at = 0;
    return {
      next() {
        at++;
        return { value: orUndefined(at), done: at > 3 };
      },
    };
  }
}

export function absent(n: number): string {
  let text = "";
  for (const value of Array.from(new Missing())) text += `${word(value)} `;
  for (const value of new Set(new Missing())) text += `${word(value)} `;
  return `${text}${n}`;
}

export function widened(n: number): string {
  let text = "";
  for (const value of Array.from<unknown>(new Declared())) text += `${word(value)} `;
  for (const value of new Set<unknown>(new Declared())) text += `${word(value)} `;
  for (const value of Array.from<unknown>(made())) text += `${word(value)} `;
  for (const value of new Set<unknown>(made())) text += `${word(value)} `;
  return `${text}${n}`;
}

function* delegates(): Generator<unknown> {
  yield* new Declared();
  yield* new Undeclared();
  yield* made();
}

export function delegated(n: number): string {
  let text = "";
  for (const value of delegates()) text += `${word(value)} `;
  return `${text}${n}`;
}

export function assigned(n: number): string {
  let text = "";
  let value: unknown = n;
  for (value of new Declared()) text += `${word(value)} `;
  for (value of new Undeclared()) text += `${word(value)} `;
  for (value of made()) text += `${word(value)} `;
  const holder: { held: unknown } = { held: value };
  for (holder.held of new Undeclared()) text += `${word(holder.held)} `;
  return `${text}${n}`;
}

export function mapped(n: number): string {
  const words = Array.from(new Undeclared(), (value: unknown) => word(value));
  const more = Array.from(made(), (value: unknown, at) => `${at}${word(value)}`);
  return `${words.join(" ")} ${more.join(" ")} ${n}`;
}

const nullable: (string | null)[] = ["one", null];
const optional: (string | undefined)[] = ["one", undefined];
const both: [string | null, string | null] = ["one", null];
const table = new Map<string, string | null>([["a", "one"], ["b", null]]);

function* lists(): Generator<unknown> {
  yield* nullable;
  yield* optional;
  yield* table.values();
}

export function listed(n: number): string {
  let text = "";
  let value: unknown = n;
  for (value of nullable) text += `${word(value)} `;
  for (value of optional) text += `${word(value)} `;
  for (value of both) text += `${word(value)} `;
  for (value of table.values()) text += `${word(value)} `;
  for (const held of Array.from<unknown>(nullable)) text += `${word(held)} `;
  for (const held of new Set<unknown>(optional)) text += `${word(held)} `;
  const copied: unknown[] = [...nullable];
  copied.push(...optional);
  for (const held of copied) text += `${word(held)} `;
  for (const held of lists()) text += `${word(held)} `;
  return `${text}${n}`;
}

function later(at: number): Promise<string | null> {
  return Promise.resolve(orNull(at));
}
async function laterUndefined(at: number): Promise<string | undefined> {
  return orUndefined(at);
}
function laterPoint(at: number): Promise<Point | null> {
  return Promise.resolve(orNoPoint(at));
}

class Promises {
  [Symbol.iterator]() {
    let at = 0;
    return {
      next() {
        at++;
        return { value: later(at), done: at > 3 };
      },
    };
  }
}

class Points {
  [Symbol.iterator]() {
    let at = 0;
    return {
      next() {
        at++;
        if (at < 4) return { value: laterPoint(at), done: false as const };
        return { value: undefined, done: true as const };
      },
    };
  }
}

function* promised(): Generator<Promise<string | undefined>> {
  yield laterUndefined(1);
  yield laterUndefined(2);
}

export async function awaited(n: number): Promise<string> {
  let text = "";
  let length = n;
  for await (const value of new Promises()) {
    text += `${word(value)} `;
    if (value !== null) length += value.length;
  }
  return `${text}${length}`;
}

export async function settled(n: number): Promise<string> {
  let text = "";
  let length = n;
  let value: unknown = n;
  for await (value of new Promises()) {
    text += `${word(value)} `;
    if (typeof value === "string") length += value.length;
  }
  const holder: { held: unknown } = { held: value };
  for await (holder.held of new Promises()) text += `${word(holder.held)} `;
  for await (value of new Points()) text += `${word(value)} `;
  for await (value of promised()) text += `${word(value)} `;
  for await (value of [later(1), later(2)]) text += `${word(value)} `;
  for await (value of nullable) text += `${word(value)} `;
  return `${text}${length}`;
}

async function* names(): AsyncGenerator<string | null> {
  yield later(1);
  yield null;
  yield orNull(2);
}

async function* hands(): AsyncGenerator<unknown> {
  yield* new Promises();
  yield* promised();
  yield* nullable;
  yield* names();
  yield later(2);
  yield laterUndefined(2);
}

export async function handed(n: number): Promise<string> {
  let text = "";
  let length = n;
  for await (const value of hands()) {
    text += `${word(value)} `;
    if (typeof value === "string") length += value.length;
  }
  return `${text}${length}`;
}
