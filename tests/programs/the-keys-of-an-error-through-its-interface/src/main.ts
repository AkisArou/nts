// The keys of an error held as an interface that extends `Error`: those of the
// class the error is of. `name` is one where its constructor assigns it.
//
// The control is an interface, and its class, that extend no error.

interface Failure extends Error {
  readonly code: string;
}

class ReadError extends Error implements Failure {
  readonly code = "E_READ";

  constructor(message: string) {
    super(message);
    this.name = "ReadError";
  }
}

class WriteError extends Error implements Failure {
  readonly code = "E_WRITE";
  size: number;

  constructor(message: string, size: number) {
    super(message);
    this.size = size;
  }
}

interface Named {
  name: string;
  readonly code: string;
  hint?: string;
}

class Plain implements Named {
  name = "";
  readonly code = "E_FAILED";
  hint?: string;

  constructor() {
    this.name = "Plain";
  }
}

function failure(n: number): Failure {
  return n > 1 ? new ReadError(`m${n}`) : new WriteError(`m${n}`, n);
}

function plain(): Named {
  return new Plain();
}

export function listed(n: number): string {
  const held = failure(n);
  let walked = "";
  for (const key in held) walked += `${key} `;
  return `${Object.keys(held).join()} ${Object.entries(held).length} ${walked}`;
}

export function written(n: number): string {
  return JSON.stringify(failure(n));
}

export function control(): string {
  return Object.keys(plain()).join();
}

for (const n of [0, 3]) {
  console.log(control());
  console.log(listed(n));
  console.log(written(n));
}
