// `{ ...error }` has the properties the error itself has and lists: `message`,
// `stack` and an inherited `name` are not copied. One the literal writes itself
// is the copy's own, in its place.
//
// The control copies a class that is none.

class Failure extends Error {
  code = "E_FAILED";
}

class NamedFailure extends Error {
  code: string;

  constructor(code: string) {
    super("m");
    this.name = "NamedFailure";
    this.code = code;
  }
}

class Plain {
  code = "E_FAILED";
  message = "m";
}

interface Report {
  code: string;
  message: string;
}

export function control(): string {
  const copy = { ...new Plain() };
  return `${Object.keys(copy).join()} ${JSON.stringify(copy)}`;
}

export function copied(n: number): string {
  const copy = { ...new Failure(`m${n}`) };
  let walked = "";
  for (const key in copy) walked += `${key} `;
  return `${Object.keys(copy).join()} ${Object.values(copy).join()} ${walked}${JSON.stringify(copy)}`;
}

export function named(n: number): string {
  const copy = { ...new NamedFailure(`E${n}`), size: n };
  return `${Object.keys(copy).join()} ${JSON.stringify(copy)} ${copy.name}`;
}

export function withItsMessage(n: number): string {
  const error = new Failure(`m${n}`);
  const copy = { ...error, message: error.message };
  return `${Object.keys(copy).join()} ${JSON.stringify(copy)} ${copy.message}`;
}

export function withItsName(n: number): string {
  const error = new Failure(`m${n}`);
  const copy = { ...error, name: error.name, message: error.message, stack: "" };
  return `${Object.keys(copy).join()} ${JSON.stringify(copy)}`;
}

export function before(n: number): string {
  const error = new Failure(`m${n}`);
  const copy = { size: n, ...error, message: "last" };
  return `${Object.keys(copy).join()} ${JSON.stringify(copy)}`;
}

export function namedAgain(n: number): string {
  const error = new NamedFailure(`E${n}`);
  const copy = { ...error, name: "again", message: error.message };
  return `${Object.keys(copy).join()} ${JSON.stringify(copy)}`;
}

function report(error: Failure): Report {
  return { ...error, message: error.message };
}

export function asAType(n: number): string {
  const made = report(new Failure(`m${n}`));
  return `${made.code} ${made.message}`;
}

export function ofAPlainError(n: number): string {
  const copy = { ...new Error(`m${n}`), n };
  return `${Object.keys(copy).join()} ${JSON.stringify(copy)}`;
}

for (const n of [0, 3]) {
  console.log(control());
  console.log(copied(n));
  console.log(named(n));
  console.log(withItsMessage(n));
  console.log(withItsName(n));
  console.log(before(n));
  console.log(namedAgain(n));
  console.log(asAType(n));
  console.log(ofAPlainError(n));
}
