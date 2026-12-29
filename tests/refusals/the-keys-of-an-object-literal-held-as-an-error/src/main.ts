// expect: an `Object` static or `for...in` over an error that may be an object literal, which has other keys
//
// A literal of the type `Error` has `name` and `message` for keys, and an error
// has neither.
//
// The control is a class of errors, which no literal is held as.

class Failure extends Error {
  code = "E_FAILED";
}

function made(message: string): Error {
  return message === "" ? { name: "Plain", message } : new Error(message);
}

export function listed(message: string): string {
  return Object.keys(made(message)).join();
}

export function control(message: string): string {
  return Object.keys(new Failure(message)).join();
}
