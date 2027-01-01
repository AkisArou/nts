class CustomError extends Error {}

export function messages(): string {
  const absent = new Error();
  const undefinedMessage = new TypeError(undefined);
  const items = [1];
  const aggregate = new AggregateError(items, undefined);
  const derived = new CustomError();
  return `${absent.hasOwnProperty("message")} ${Object.hasOwn(undefinedMessage, "message")} ` +
    `${Object.prototype.hasOwnProperty.call(aggregate, "message")} ${Object.hasOwn(derived, "message")} ` +
    `${"message" in absent}`;
}

export function causes(): string {
  const absent = new TypeError("plain");
  const explicit = new Error(undefined, { cause: undefined });
  const items = [1];
  const aggregate = new AggregateError(items, "", { cause: 1 });
  const derived = new CustomError("with cause", { cause: null });
  return `${absent.hasOwnProperty("cause")} ${Object.hasOwn(explicit, "cause")} ` +
    `${Object.prototype.hasOwnProperty.call(aggregate, "cause")} ${Object.hasOwn(derived, "cause")}`;
}

export function computed(which: number): string {
  const key: string = which === 0 ? "message" : which === 1 ? "cause" : "missing";
  const absent = new Error();
  const explicit = new TypeError("", { cause: undefined });
  const items = [1];
  const aggregate = new AggregateError(items, "aggregate");
  const derived = new CustomError(undefined, { cause: true });
  return `${absent.hasOwnProperty(key)} ${Object.hasOwn(explicit, key)} ` +
    `${Object.prototype.hasOwnProperty.call(aggregate, key)} ${Object.hasOwn(derived, key)}`;
}

export function control(): string {
  const error = new Error("x");
  return `${error.hasOwnProperty("message")} ${Object.hasOwn(error, "message")} ` +
    `${Object.prototype.hasOwnProperty.call(error, "message")}`;
}
