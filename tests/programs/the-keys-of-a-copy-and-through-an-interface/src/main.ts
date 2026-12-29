// The keys of a class's object through the interface it implements, and of a
// copy of it. `tests/refusals/the-keys-of-a-copy-of-an-error`,
// `the-keys-of-an-error-through-its-interface` and
// `json-of-a-copy-of-an-error` are the same three with a class that extends
// `Error`, which are refused.
//
// The control reads one property and lists nothing, of an error's copy.

interface Named {
  name: string;
  readonly code: string;
  hint?: string;
}

class Plain implements Named {
  name = "";
  readonly code = "E_FAILED";
  hint?: string;

  constructor(name: string) {
    this.name = name;
  }
}

class Said {
  code = "E_SAID";
  message: string;

  constructor(message: string) {
    this.message = message;
  }
}

class Failure extends Error {
  code: string;

  constructor(code: string) {
    super("m");
    this.code = code;
  }
}

function plain(name: string): Named {
  return new Plain(name);
}

export function control(n: number): string {
  const copy = { ...new Failure(`E${n}`) };
  return copy.code;
}

export function throughTheInterface(n: number): string {
  const held = plain(`n${n}`);
  let walked = "";
  for (const key in held) walked += `${key} `;
  return `${Object.keys(held).join()} ${Object.entries(held).length} ${walked}`;
}

export function ofACopy(n: number): string {
  const copy = { ...new Plain(`n${n}`), size: n };
  return `${Object.keys(copy).join()} ${Object.values(copy).length}`;
}

export function written(n: number): string {
  const copy = { ...new Plain(`n${n}`), size: n };
  return `${JSON.stringify(plain(`n${n}`))} ${JSON.stringify(copy)}`;
}

export function messageOfACopy(n: number): string {
  const copy = { ...new Said(`m${n}`), depth: n };
  const { message, code } = copy;
  return `${copy.message} ${message} ${code}`;
}

export function messageWrittenAgain(n: number): string {
  const failure = new Failure(`E${n}`);
  const copy = { ...failure, message: `${failure.message}${n}` };
  return `${copy.message} ${copy.code}`;
}

for (const n of [0, 3]) {
  console.log(control(n));
  console.log(throughTheInterface(n));
  console.log(ofACopy(n));
  console.log(written(n));
  console.log(messageOfACopy(n));
  console.log(messageWrittenAgain(n));
}
