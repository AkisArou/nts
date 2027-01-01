interface Entry {
  count: number;
  name: string;
  aliases?: string;
}

function read(entry: Entry, key: string): unknown {
  // @ts-expect-error TS7053: the key does not have a closed set of names.
  return entry[key];
}

function readIfPresent(entry: Entry, key: string): unknown {
  // @ts-expect-error TS7053: the presence test does not narrow the key's type.
  return key in entry ? entry[key] : undefined;
}

function write(entry: Entry, key: string, value: number | string): void {
  // @ts-expect-error TS7053: the chosen field supplies the store's type.
  entry[key] = value;
}

function render(value: unknown): string {
  return `${typeof value}:${String(value)}`;
}

export function literal(n: number): string {
  const entry: Entry = { count: n, name: "before" };
  if (n > 1) entry.aliases = n > 2 ? "also" : undefined;
  const before = render(read(entry, "aliases"));
  const guarded = render(readIfPresent(entry, "aliases"));
  write(entry, "count", n + 4);
  write(entry, "name", "after");
  return `${before},${guarded},${render(read(entry, "count"))},${render(read(entry, "name"))},${render(read(entry, "missing"))}`;
}

class Base {
  count = 4;
  name = "base";
}

class Derived extends Base {
  extra = "derived";
}

function readInstance(entry: Base, key: string): unknown {
  // @ts-expect-error TS7053: the runtime instance supplies the available names.
  return entry[key];
}

export function instance(n: number): string {
  const entry: Base = n > 1 ? new Derived() : new Base();
  return `${render(readInstance(entry, "name"))},${render(readInstance(entry, "extra"))}`;
}
