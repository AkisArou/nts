// Classes of errors laid out alike whose keys differ: one assigns `name` in its
// constructor, one leaves it to the prototype, one is `Error` itself. Which an
// object is of says which keys it has, whatever type it is held at.
//
// The control holds each at its own class.

class NotFound extends Error {
  constructor(what: string) {
    super(`${what} not found`);
    this.name = "NotFound";
  }
}

class Quiet extends Error {}

class Nested extends NotFound {}

// Its parent is an error too, and has no key.
class OutOfRange extends RangeError {
  constructor(at: number) {
    super(`${at}`);
    this.name = "OutOfRange";
  }
}

// No error, and its fields are an error's.
class Said {
  message = "said";
  name: string;

  constructor(name: string) {
    this.name = name;
  }
}

function made(n: number): Error {
  if (n === 0) return new NotFound("a");
  if (n === 1) return new Quiet("b");
  if (n === 2) return new Nested("c");
  if (n === 3) return new RangeError("d");
  if (n === 4) return new OutOfRange(n);
  return new Error("e");
}

export function control(): string {
  return `${Object.keys(new NotFound("a")).length} ${Object.keys(new Quiet("b")).length}`;
}

export function heldAsAnError(n: number): string {
  const error = made(n);
  return `${Object.keys(error).join()} ${JSON.stringify(error)} ${error.name}`;
}

export function inObjects(n: number): string {
  const error = made(n);
  return `${JSON.stringify({ error })} ${JSON.stringify([error, made(0), made(3)])}`;
}

export function caught(n: number): string {
  try {
    throw made(n);
  } catch (error) {
    if (!(error instanceof Error)) return "";
    let walked = "";
    for (const key in error) walked += `${key} `;
    return `${walked}${JSON.stringify(error)}`;
  }
}

export function hasItsOwnName(n: number): string {
  const error = made(n);
  const quiet = new Quiet("q");
  return `${Object.hasOwn(error, "name")} ${error.hasOwnProperty("name")} ${Object.hasOwn(quiet, "name")} ${Object.hasOwn(new Nested("n"), "name")}`;
}

export function thrownByTheRuntime(n: number): string {
  try {
    return "x".repeat(-1 - n);
  } catch (error) {
    return `${error instanceof RangeError} ${error instanceof Error ? Object.keys(error).length : -1} ${JSON.stringify(error)}`;
  }
}

export function asUnknown(n: number): string {
  let value: unknown = made(n);
  if (n > 4) value = new Said(`s${n}`);
  return JSON.stringify({ value, n });
}

for (const n of [0, 1, 2, 3, 4, 5]) {
  console.log(control());
  console.log(heldAsAnError(n));
  console.log(inObjects(n));
  console.log(caught(n));
  console.log(hasItsOwnName(n));
  console.log(thrownByTheRuntime(n));
  console.log(asUnknown(n));
}
