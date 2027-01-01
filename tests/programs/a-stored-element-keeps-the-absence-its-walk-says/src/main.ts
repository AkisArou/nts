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
