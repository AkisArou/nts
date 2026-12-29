// expect: an `Object` static or `for...in` over an error whose `name` the program may assign, which can make it a key
//
// `rename` may be given any `Failure`, whose keys then have a `name` last.
//
// The control is a class whose errors nothing outside it names.

class Failure extends Error {
  code = "E_FAILED";
}

class Other extends Error {
  code = "E_OTHER";
  size = 1;
}

function rename(error: Failure, name: string): Failure {
  error.name = name;
  return error;
}

export function listed(name: string): string {
  return Object.keys(rename(new Failure("m"), name)).join();
}

export function control(message: string): string {
  return Object.keys(new Other(message)).join();
}
