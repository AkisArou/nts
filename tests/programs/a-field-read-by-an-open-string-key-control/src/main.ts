interface Entry {
  count: number;
  name: string;
  aliases?: string;
}

function read(entry: Entry, key: string): unknown {
  if (key === "count") return entry.count;
  if (key === "name") return entry.name;
  if (key === "aliases") return entry.aliases;
  return undefined;
}

function readIfPresent(entry: Entry, key: string): unknown {
  if (key === "aliases" && "aliases" in entry) return entry.aliases;
  if (key === "count") return entry.count;
  if (key === "name") return entry.name;
  return undefined;
}

function write(entry: Entry, key: string, value: number | string): void {
  if (key === "count" && typeof value === "number") entry.count = value;
  if (key === "name" && typeof value === "string") entry.name = value;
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
  if (key === "count") return entry.count;
  if (key === "name") return entry.name;
  if (key === "extra" && entry instanceof Derived) return entry.extra;
  return undefined;
}

export function instance(n: number): string {
  const entry: Base = n > 1 ? new Derived() : new Base();
  return `${render(readInstance(entry, "name"))},${render(readInstance(entry, "extra"))}`;
}
