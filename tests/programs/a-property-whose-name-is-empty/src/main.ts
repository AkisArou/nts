// `{ "": n }` declares a property like any other. The C and LLVM backends
// spelled its field with the empty identifier and stopped the compiler. Beside
// it are the names whose spellings are nearest to the one it now has.
//
// The control is the same object with a key that is an identifier.

type Named = { "": number; _: number; __: number };

function named(n: number): Named {
  return { "": n, _: n + 1, __: n + 2 };
}

class Holder {
  "": string;
  readonly _: number;
  constructor(n: number) {
    this[""] = "h" + n;
    this._ = n;
  }
}

export function read(n: number): number {
  const box: { "": number } = { "": n };
  return box[""];
}

export function neighbours(n: number): string {
  const all = named(n);
  all[""] += 10;
  return all[""] + " " + all._ + " " + all.__;
}

export function ofAClass(n: number): string {
  const holder = new Holder(n);
  holder[""] += "!";
  return holder[""] + holder._;
}

export function keys(n: number): string {
  const all = named(n);
  return JSON.stringify(Object.keys(all)) + JSON.stringify(all);
}

/** Control: a key that is an identifier. */
export function controlNamed(n: number): number {
  const box: { key: number } = { key: n };
  return box["key"];
}
