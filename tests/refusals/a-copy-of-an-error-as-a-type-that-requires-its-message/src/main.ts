// expect: a copy of an error as a type that requires its `message`, which the copy does not have
//
// The checker accepts the copy, whose type it gives every property of the
// error. The copy made has only `code`.
//
// The control writes the `message` itself.

class Failure extends Error {
  code = "E_FAILED";
}

interface Report {
  code: string;
  message: string;
}

export function copied(message: string): Report {
  return { ...new Failure(message) };
}

export function control(message: string): Report {
  const error = new Failure(message);
  return { ...error, message: error.message };
}
