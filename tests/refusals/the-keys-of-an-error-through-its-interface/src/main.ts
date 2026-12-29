// expect: an `Object` static or `for...in` over an error, whose `message`, `name` and `stack` are not among its keys
//
// The class assigns `this.name`, which makes it a key of the error's own. It
// compiled, and stopped where the keys were read.
//
// The control is an interface, and its class, that extend no error.

interface Failure extends Error {
  readonly code: string;
}

class FailureError extends Error implements Failure {
  readonly code = "E_FAILED";

  constructor(message: string) {
    super(message);
    this.name = "Failure";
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

function failure(message: string): Failure {
  return new FailureError(message);
}

function plain(): Named {
  return new Plain();
}

export function listed(message: string): string {
  return Object.keys(failure(message)).join();
}

export function control(): string {
  return Object.keys(plain()).join();
}
