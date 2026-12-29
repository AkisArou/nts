// expect: `message` of a copy of an error, which the copy does not have: it is `undefined`, where its type says otherwise
//
// An error's `message` is its own and not enumerable, so `{ ...error }` has
// none: `copy.message` is `undefined`, where its type says a string. It read
// the error's.
//
// `control` copies a class that is no error, and `written` an error whose copy
// writes a `message` itself.

class Failure extends Error {
  code = "E_FAILED";
}

class Plain {
  code = "E_FAILED";
  message = "m";
}

export function copied(message: string): string {
  const copy = { ...new Failure(message), size: 1 };
  return copy.message;
}

export function destructured(text: string): string {
  const copy = { ...new Failure(text), depth: 1 };
  const { message, code } = copy;
  return message + code;
}

export function control(): string {
  const copy = { ...new Plain(), size: 1 };
  return copy.message;
}

export function written(text: string): string {
  const failure = new Failure(text);
  const copy = { ...failure, message: failure.message, wide: 1 };
  return copy.message + copy.code;
}
