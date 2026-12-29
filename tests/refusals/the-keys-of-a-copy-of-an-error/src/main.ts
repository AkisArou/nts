// expect: an `Object` static or `for...in` over a copy of an error, whose `message`, `name` and `stack` are not among its keys
//
// `{ ...error }` has the properties the error itself has and lists: `code`. The
// copy holds `message` and `name` as fields like any others, so its keys were
// `name,message,code`. The refusal follows the copy, whose type no longer says
// that it was an error.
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

export function copied(message: string): string {
  const copy = { ...new Failure(message) };
  return Object.keys(copy).join();
}

export function control(): string {
  const copy = { ...new Plain() };
  return Object.keys(copy).join();
}
