class Coded extends Error {
  code = 1;
}
class Limited extends RangeError {}

function written(error: Error): string {
  return ["name" in error, "message" in error, "stack" in error, "code" in error, "cause" in error].join();
}

function computed(error: Error): string {
  const answers: boolean[] = [];
  for (const key of ["name", "message", "stack", "code", "cause"]) {
    answers.push(key in error);
  }
  return answers.join();
}

export function errorKeys(n: number): string {
  const errors: Error[] = [
    new Coded("c"), new Limited(), new TypeError("t"), new Error(), new Error("", { cause: undefined }),
    { name: "plain", message: "no stack" }, { message: "with cause", name: "plain", cause: undefined },
  ];
  const answers: string[] = [];
  for (const error of errors) {
    answers.push(written(error), computed(error));
  }
  return [answers.join("|"), n].join();
}

// expect-ir: all: count const in knownStack == 1
// expect-ir: all: no instanceof in knownStack
// expect-ir: all: no call in knownStack
export function knownStack(): boolean {
  return "stack" in new TypeError();
}

class GenericBase<T> extends Error {
  payload: T;
  constructor(payload: T, message?: string) {
    super(message, { cause: payload });
    this.payload = payload;
  }
}
class GenericLeaf<T> extends GenericBase<T> {
  kind = "leaf";
}

function ownGeneric<T extends number | { id: number }>(payload: T, message?: string): string {
  const value: GenericLeaf<T> = new GenericLeaf(payload, message);
  return [
    Object.hasOwn(value, "message"), Object.hasOwn(value, "stack"), Object.hasOwn(value, "cause"),
    "message" in value, value.payload === payload, Object.keys(value).join(), String(value),
  ].join("|");
}

export function genericErrorKeys(n: number): string {
  return [
    ownGeneric<number>(n, ""), ownGeneric<{ id: number }>({ id: 9 }),
    Object.hasOwn(new Error(), "cause"), Object.hasOwn(new Error("", { cause: undefined }), "cause"),
  ].join(";");
}

function writeMessage(value: { message: string }): void {
  value.message = "later";
}

function hasWrittenMessage(value: { message: string }): boolean {
  return Object.hasOwn(value, "message");
}

export function assignedMessage(n: number): string {
  const value = new Error();
  const before = hasWrittenMessage(value);
  const write = () => writeMessage(value);
  if (n > 0) write();
  return [before, hasWrittenMessage(value), "message" in value, value.message, hasWrittenMessage({ message: "plain" })].join();
}
