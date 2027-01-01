const has = Object.prototype.hasOwnProperty;
const colors = { red: 1, green: 2 };

export function fromPrototype(n: number): string {
  const key = n > 0 ? "red" : "blue";
  return [has.call(colors, key), Object.prototype.hasOwnProperty.call(colors, key), n].join();
}

export function fromLiteral(n: number): string {
  const own = {}.hasOwnProperty;
  const key = n > 0 ? "green" : "blue";
  return [own.call(colors, key), ({}).hasOwnProperty.call(colors, key), n].join();
}

export function nullable(n: number): string {
  const receiver = n > 0 ? colors : undefined;
  try {
    return has.call(receiver, "red") ? "found" : "missing";
  } catch (error) {
    return error instanceof TypeError ? "TypeError" : "unexpected";
  }
}

class Optional {
  declare marked?: number;

  constructor(n: number) {
    if (n > 0) this.marked = n;
  }
}

export function optionalKey(n: number): string {
  return [
    has.call(new Optional(n), "marked"),
    has.call(new Error(n > 0 ? "" : undefined), "message"),
    n,
  ].join();
}
