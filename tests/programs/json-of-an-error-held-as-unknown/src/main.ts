// `JSON.stringify` of an error held as `unknown`: its `message` is its own and
// not enumerable, so a plain error writes `{}`, and a class's error the fields
// its class declares. A copy of one has those fields and no `message`.
//
// The control is an object that is no error.

class Failure extends Error {
  code: number;

  constructor(code: number) {
    super("m");
    this.code = code;
  }
}

export function control(n: number): string {
  const held: unknown = { message: "m", code: n };
  return JSON.stringify(held);
}

export function plain(n: number): string {
  const held: unknown = new Error(`m${n}`);
  return JSON.stringify(held);
}

export function ofAClass(n: number): string {
  const held: unknown = new Failure(n);
  return JSON.stringify(held);
}

export function ofACopy(n: number): string {
  const held: unknown = { ...new Failure(n), n };
  return JSON.stringify(held);
}

for (const n of [0, 3]) {
  console.log(control(n));
  console.log(plain(n));
  console.log(ofAClass(n));
  console.log(ofACopy(n));
}
