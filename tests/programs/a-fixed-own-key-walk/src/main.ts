// A direct consumer has no key array or entry pairs. Escaping entries keep
// their snapshots and their identity.
// expect-ir: all: no array.new in keys
// expect-ir: all: no array.new in entries
// expect-ir: all: no object.new in entries
// expect-ir: all: no array.new in values
// expect-ir: all: no array.new in forIn
// expect-ir: all: no array.new in size
// expect-ir: all: count array.new in escaping >= 1

interface Options {
  page: number;
  sort?: string;
}
function options(n: number): Options {
  if (n < 0) return { page: n };
  if (n === 0) return { page: n, sort: undefined };
  return { page: n, sort: "name" };
}

export function keys(n: number): string {
  let text = "";
  for (const key of Object.keys(options(n))) text += key + ";";
  return text;
}

export function entries(n: number): number {
  let total = 0;
  try {
    for (const [key, value] of Object.entries(options(n))) {
      if (key === "sort" && n === 3) break;
      if (key === "sort" && n === 7) throw key;
      if (typeof value === "string") total += value.length;
      else if (typeof value === "number") total += value;
      else total += 100;
    }
  } catch (error) {
    total += 1000;
  }
  return total;
}

export function values(n: number): string {
  let text = "";
  for (const value of Object.values(options(n))) text += String(value) + ";";
  return text;
}

export function forIn(n: number): string {
  let text = "";
  for (const key in options(n)) {
    if (key === "page" && n === 3) continue;
    text += key + ";";
  }
  return text;
}

export function size(n: number): number {
  return Object.keys(options(n)).length;
}

function readNarrow(value: { visible: number }): string {
  let text = "";
  for (const key of Object.keys(value)) text += key + ";";
  return text;
}

export function wider(n: number): string {
  const full = { before: "a", visible: n, after: "b" };
  return n > 0 ? readNarrow(full) : readNarrow({ visible: n });
}

export function mutation(n: number): string {
  const target: { keep: number; later?: string } =
    n > 0 ? { keep: n, later: "old" } : { keep: n };
  let text = "";
  for (const [key, value] of Object.entries(target)) {
    if (n > 0) delete target.later;
    else target.later = "new";
    text += key + ":" + String(value) + ";";
  }
  return text;
}

let saved: [string, string | number | undefined][] = [];

export function escaping(n: number): string {
  const snapshot = Object.entries(options(n));
  saved = snapshot;
  let text = "";
  for (const [key, value] of snapshot) text += key + ":" + String(value) + ";";
  return text + String(saved === snapshot);
}
