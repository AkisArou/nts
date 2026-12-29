// An interface that extends `Error`, and the class that implements it. The
// interface's fields took the order of `record` below, which writes `name`
// before `message` and is no `Failure`: it lacks `code`. An `Error` holds
// `message` first, so the class could no longer be returned as its interface.
//
// The control is an interface with its own optional property, whose literals do
// decide its order.

export interface Failure extends Error {
  readonly code: string;
  errno: number;
}

class FailureError extends Error implements Failure {
  readonly code = "E_FAILED";
  errno: number;

  constructor(errno: number, call: string) {
    super(`${call} failed`);
    this.name = "Failure";
    this.errno = errno;
  }
}

function failure(errno: number, call: string): Failure {
  return new FailureError(errno, call);
}

interface Options {
  size?: number;
  mode: string;
  path: string;
}

export function control(n: number): string {
  const given: Options = { path: `p${n}`, mode: "r" };
  return `${Object.keys(given).join()} ${given.path} ${given.mode} ${given.size}`;
}

export function record(n: number): string {
  const written = { name: `n${n}`, message: "m" };
  return `${Object.keys(written).join()} ${written.name} ${written.message}`;
}

export function returned(n: number): string {
  const error = failure(n, "open");
  return `${error.name} ${error.message} ${error.code} ${error.errno} ${error instanceof Error}`;
}

export function thrown(n: number): string {
  try {
    throw failure(n, "read");
  } catch (error) {
    return error instanceof FailureError ? `${error.message} ${error.errno}` : "another";
  }
}

for (const n of [0, 3]) {
  console.log(control(n));
  console.log(record(n));
  console.log(returned(n));
  console.log(thrown(n));
}
