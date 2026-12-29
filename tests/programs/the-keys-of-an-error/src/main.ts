// The own keys of an error. `message`, `stack` and `cause` are its own and not
// enumerable; `name` is `Error.prototype`'s until a constructor assigns one or
// a class declares it, and then it is a key at the place that gave it.
//
// The control is an error nothing gives a `name`, which has none among its keys.

class Unnamed extends Error {
  readonly status: number;

  constructor(status: number) {
    super("unnamed");
    this.status = status;
  }
}

class Failure extends Error {
  readonly code = "E_FAILED";
  errno: number;

  constructor(errno: number, call: string) {
    super(`${call} failed`, { cause: errno });
    this.name = "Failure";
    this.errno = errno;
  }
}

class PathFailure extends Failure {
  readonly path: string;

  constructor(errno: number, path: string) {
    super(errno, "open");
    this.path = path;
  }
}

// The second assignment moves no key.
class RenamedFailure extends Failure {
  dest = "to";

  constructor(errno: number) {
    super(errno, "rename");
    this.name = "Renamed";
  }
}

// A field has its own place among the fields.
class Declared extends Error {
  before = 1;
  name = "Declared";
  after: number;

  constructor(after: number) {
    super("declared");
    this.after = after;
  }
}

class Assigned extends Error {
  before = 1;
  after: number;

  constructor(after: number) {
    super("assigned");
    this.name = "Assigned";
    this.after = after;
  }
}

// Its `name` is a field like another, whatever an error's is.
class Animal {
  readonly legs: number;
  name = "";

  constructor(legs: number, name: string) {
    this.legs = legs;
    if (legs > 0) this.name = name;
  }
}

export function control(n: number): string {
  const error = new Unnamed(n);
  return `${Object.keys(error).join()} ${JSON.stringify(error)} ${error.name}`;
}

export function aFieldAndAnAssignment(n: number): string {
  const declared = new Declared(n);
  const assigned = new Assigned(n);
  return `${Object.keys(declared).join()} ${JSON.stringify(declared)} ${Object.keys(assigned).join()} ${JSON.stringify(assigned)}`;
}

function list(error: Failure): string {
  let walked = "";
  for (const key in error) walked += `${key} `;
  return `${Object.keys(error).join()} ${Object.entries(error).length} ${walked}${JSON.stringify(error)}`;
}

export function throughTheClass(n: number): string {
  return `${list(new Failure(n, "read"))}| ${list(new PathFailure(n, "p"))}| ${list(new RenamedFailure(n))}`;
}

export function inside(n: number): string {
  const error = new Error(`m${n}`);
  const errors = [new Failure(n, "a"), new PathFailure(n, "b")];
  return `${JSON.stringify({ error })} ${JSON.stringify([error, error])} ${JSON.stringify({ errors, n })}`;
}

// Held as `Error`, each still has its own.
function keysOf(error: Error): string {
  return `${Object.keys(error).join()} ${JSON.stringify(error)}`;
}

export function asAnError(n: number): string {
  return [new Error("plain"), new Failure(n, "a"), new PathFailure(n, "b"), new Unnamed(n), new RangeError("r")]
    .map((error) => keysOf(error))
    .join("|");
}

export function caught(n: number): string {
  try {
    if (n > 1) throw new PathFailure(n, "c");
    throw new Unnamed(n);
  } catch (thrown: unknown) {
    if (thrown instanceof Failure) return `failure ${Object.keys(thrown).join()} ${JSON.stringify(thrown)}`;
    if (thrown instanceof Unnamed) return `unnamed ${Object.keys(thrown).join()}`;
    return "";
  }
}

export function another(n: number): string {
  const animal = new Animal(n, `a${n}`);
  return `${Object.keys(animal).join()} ${JSON.stringify(animal)}`;
}

for (const n of [0, 3]) {
  console.log(control(n));
  console.log(aFieldAndAnAssignment(n));
  console.log(throughTheClass(n));
  console.log(inside(n));
  console.log(asAnError(n));
  console.log(caught(n));
  console.log(another(n));
}
