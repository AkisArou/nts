// A copy of an error is an `Error` where it has what the type requires: a
// `name` of its own, which the class assigned or the literal writes, and the
// `message` the literal writes.
//
// The control passes the error itself.

class Failure extends Error {
  code: number;

  constructor(message: string, code: number) {
    super(message);
    this.name = "Failure";
    this.code = code;
  }
}

function described(error: Error): string {
  return `${error.name}: ${error.message}`;
}

function coded(error: Failure): string {
  return `${error.name} ${error.message} ${error.code}`;
}

export function control(n: number): string {
  return described(new Failure(`m${n}`, n));
}

export function withItsMessage(n: number): string {
  const error = new Failure(`m${n}`, n);
  return described({ ...error, message: error.message });
}

export function withBoth(n: number): string {
  const error = new Error(`m${n}`);
  return described({ ...error, name: error.name, message: error.message });
}

export function held(n: number): string {
  const error = new Failure(`m${n}`, n);
  const copy: Error = { ...error, message: `${error.message} again` };
  return described(copy);
}

export function asItsOwnClass(n: number): string {
  const error = new Failure(`m${n}`, n);
  return coded({ ...error, message: error.message });
}

for (const n of [0, 3]) {
  console.log(control(n));
  console.log(withItsMessage(n));
  console.log(withBoth(n));
  console.log(held(n));
  console.log(asItsOwnClass(n));
}
