// expect: `JSON.stringify` of a copy of an error, whose `message`, `name` and `stack` are not among its keys
//
// The text named `name` and `message`, which the copy does not have.
//
// The control copies a class that is none.

class Failure extends Error {
  code = "E_FAILED";
}

class Plain {
  code = "E_FAILED";
  message = "m";
  hint?: string;
}

export function written(message: string): string {
  return JSON.stringify({ ...new Failure(message), size: 1 });
}

export function control(): string {
  return JSON.stringify({ ...new Plain(), size: 1 });
}
