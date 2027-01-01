// The table delivers each entry in order, even when its value is
// undefined or null. Each walk is also exercised over a concrete table.
function spell(value: unknown): string {
  if (value === null) return "null";
  if (value === undefined) return "undefined";
  if (typeof value === "object") return "object";
  return typeof value + ":" + String(value);
}

class Box {
  value: number;
  constructor(value: number) {
    this.value = value;
  }
}

export function stringOrUndefined(n: number): string {
  const map = new Map<string, string | undefined>();
  map.set("first", "s" + n);
  map.set("middle", undefined);
  map.set("last", "s" + n);
  let result = "";
  for (const [k, v] of map) result += spell(k) + "=" + spell(v) + "|";
  for (const [k, v] of map.entries()) result += spell(k) + "=" + spell(v) + "|";
  for (const v of map.values()) result += spell(v) + "|";
  map.forEach((v, k) => { result += spell(k) + "=" + spell(v) + "|"; });
  for (const [k, v] of [...map]) result += spell(k) + "=" + spell(v) + "|";
  for (const [k, v] of Array.from(map)) result += spell(k) + "=" + spell(v) + "|";
  for (const pair of map) result += spell(pair[0]) + "=" + spell(pair[1]) + "|";
  for (const k of map.keys()) result += spell(k) + "|";
  for (const v of [...map.values()]) result += spell(v) + "|";
  for (const k of [...map.keys()]) result += spell(k) + "|";
  for (const v of Array.from(map.values())) result += spell(v) + "|";
  for (const k of Array.from(map.keys())) result += spell(k) + "|";
  for (const [k, v] of [...map.entries()]) result += spell(k) + "=" + spell(v) + "|";
  for (const [k, v] of Array.from(map.entries())) result += spell(k) + "=" + spell(v) + "|";
  for (var v of map.values()) result += spell(v) + "|";
  let assigned: string | undefined = "before";
  for (assigned of map.values()) result += spell(assigned) + "|";
  return result;
}

export function stringOrNull(n: number): string {
  const map = new Map<string, string | null>();
  map.set("first", "s" + n);
  map.set("middle", null);
  map.set("last", "s" + n);
  let result = "";
  for (const [k, v] of map) result += spell(k) + "=" + spell(v) + "|";
  for (const [k, v] of map.entries()) result += spell(k) + "=" + spell(v) + "|";
  for (const v of map.values()) result += spell(v) + "|";
  map.forEach((v, k) => { result += spell(k) + "=" + spell(v) + "|"; });
  for (const [k, v] of [...map]) result += spell(k) + "=" + spell(v) + "|";
  for (const [k, v] of Array.from(map)) result += spell(k) + "=" + spell(v) + "|";
  return result;
}

export function stringControl(n: number): string {
  const map = new Map<string, string>();
  map.set("first", "s" + n);
  map.set("middle", "other" + n);
  map.set("last", "s" + n);
  let result = "";
  for (const [k, v] of map) result += spell(k) + "=" + spell(v) + "|";
  for (const [k, v] of map.entries()) result += spell(k) + "=" + spell(v) + "|";
  for (const v of map.values()) result += spell(v) + "|";
  map.forEach((v, k) => { result += spell(k) + "=" + spell(v) + "|"; });
  for (const [k, v] of [...map]) result += spell(k) + "=" + spell(v) + "|";
  for (const [k, v] of Array.from(map)) result += spell(k) + "=" + spell(v) + "|";
  for (const pair of map) result += spell(pair[0]) + "=" + spell(pair[1]) + "|";
  for (const k of map.keys()) result += spell(k) + "|";
  for (const v of [...map.values()]) result += spell(v) + "|";
  for (const k of [...map.keys()]) result += spell(k) + "|";
  for (const v of Array.from(map.values())) result += spell(v) + "|";
  for (const k of Array.from(map.keys())) result += spell(k) + "|";
  for (const [k, v] of [...map.entries()]) result += spell(k) + "=" + spell(v) + "|";
  for (const [k, v] of Array.from(map.entries())) result += spell(k) + "=" + spell(v) + "|";
  for (var v of map.values()) result += spell(v) + "|";
  let assigned: string = "before";
  for (assigned of map.values()) result += spell(assigned) + "|";
  return result;
}

export function numberOrAbsent(n: number): string {
  const map = new Map<string, number | undefined | null>();
  map.set("first", n);
  map.set("middle", n % 2 === 0 ? undefined : null);
  map.set("last", n);
  let result = "";
  for (const [k, v] of map) result += spell(k) + "=" + spell(v) + "|";
  for (const [k, v] of map.entries()) result += spell(k) + "=" + spell(v) + "|";
  for (const v of map.values()) result += spell(v) + "|";
  map.forEach((v, k) => { result += spell(k) + "=" + spell(v) + "|"; });
  for (const [k, v] of [...map]) result += spell(k) + "=" + spell(v) + "|";
  for (const [k, v] of Array.from(map)) result += spell(k) + "=" + spell(v) + "|";
  return result;
}

export function numberControl(n: number): string {
  const map = new Map<string, number>();
  map.set("first", n);
  map.set("middle", n + 1);
  map.set("last", n);
  let result = "";
  for (const [k, v] of map) result += spell(k) + "=" + spell(v) + "|";
  for (const [k, v] of map.entries()) result += spell(k) + "=" + spell(v) + "|";
  for (const v of map.values()) result += spell(v) + "|";
  map.forEach((v, k) => { result += spell(k) + "=" + spell(v) + "|"; });
  for (const [k, v] of [...map]) result += spell(k) + "=" + spell(v) + "|";
  for (const [k, v] of Array.from(map)) result += spell(k) + "=" + spell(v) + "|";
  return result;
}

export function booleanOrAbsent(n: number): string {
  const map = new Map<string, boolean | undefined | null>();
  map.set("first", n % 2 === 0);
  map.set("middle", n % 2 === 0 ? undefined : null);
  map.set("last", n % 2 === 0);
  let result = "";
  for (const [k, v] of map) result += spell(k) + "=" + spell(v) + "|";
  for (const [k, v] of map.entries()) result += spell(k) + "=" + spell(v) + "|";
  for (const v of map.values()) result += spell(v) + "|";
  map.forEach((v, k) => { result += spell(k) + "=" + spell(v) + "|"; });
  for (const [k, v] of [...map]) result += spell(k) + "=" + spell(v) + "|";
  for (const [k, v] of Array.from(map)) result += spell(k) + "=" + spell(v) + "|";
  return result;
}

export function booleanControl(n: number): string {
  const map = new Map<string, boolean>();
  map.set("first", n % 2 === 0);
  map.set("middle", n % 2 !== 0);
  map.set("last", n % 2 === 0);
  let result = "";
  for (const [k, v] of map) result += spell(k) + "=" + spell(v) + "|";
  for (const [k, v] of map.entries()) result += spell(k) + "=" + spell(v) + "|";
  for (const v of map.values()) result += spell(v) + "|";
  map.forEach((v, k) => { result += spell(k) + "=" + spell(v) + "|"; });
  for (const [k, v] of [...map]) result += spell(k) + "=" + spell(v) + "|";
  for (const [k, v] of Array.from(map)) result += spell(k) + "=" + spell(v) + "|";
  return result;
}

export function objectOrUndefined(n: number): string {
  const map = new Map<string, Box | undefined>();
  map.set("first", new Box(n));
  map.set("middle", undefined);
  map.set("last", new Box(n));
  let result = "";
  for (const [k, v] of map) result += spell(k) + "=" + spell(v) + "|";
  for (const [k, v] of map.entries()) result += spell(k) + "=" + spell(v) + "|";
  for (const v of map.values()) result += spell(v) + "|";
  map.forEach((v, k) => { result += spell(k) + "=" + spell(v) + "|"; });
  for (const [k, v] of [...map]) result += spell(k) + "=" + spell(v) + "|";
  for (const [k, v] of Array.from(map)) result += spell(k) + "=" + spell(v) + "|";
  return result;
}

export function objectOrNull(n: number): string {
  const map = new Map<string, Box | null>();
  map.set("first", new Box(n));
  map.set("middle", null);
  map.set("last", new Box(n));
  let result = "";
  for (const [k, v] of map) result += spell(k) + "=" + spell(v) + "|";
  for (const [k, v] of map.entries()) result += spell(k) + "=" + spell(v) + "|";
  for (const v of map.values()) result += spell(v) + "|";
  map.forEach((v, k) => { result += spell(k) + "=" + spell(v) + "|"; });
  for (const [k, v] of [...map]) result += spell(k) + "=" + spell(v) + "|";
  for (const [k, v] of Array.from(map)) result += spell(k) + "=" + spell(v) + "|";
  return result;
}

export function objectControl(n: number): string {
  const map = new Map<string, Box>();
  map.set("first", new Box(n));
  map.set("middle", new Box(n + 1));
  map.set("last", new Box(n));
  let result = "";
  for (const [k, v] of map) result += spell(k) + "=" + spell(v) + "|";
  for (const [k, v] of map.entries()) result += spell(k) + "=" + spell(v) + "|";
  for (const v of map.values()) result += spell(v) + "|";
  map.forEach((v, k) => { result += spell(k) + "=" + spell(v) + "|"; });
  for (const [k, v] of [...map]) result += spell(k) + "=" + spell(v) + "|";
  for (const [k, v] of Array.from(map)) result += spell(k) + "=" + spell(v) + "|";
  return result;
}

/** An entry can carry two different absences at once. */
export function nullableKeyAndValue(n: number): string {
  const map = new Map<string | undefined, string | null>();
  map.set(undefined, null);
  map.set("present", "s" + n);
  let result = "";
  for (const [k, v] of [...map]) result += spell(k) + "=" + spell(v) + "|";
  for (const [k, v] of Array.from(map)) result += spell(k) + "=" + spell(v) + "|";
  for (const k of map.keys()) result += spell(k) + "|";
  return result;
}

export function setOrAbsent(n: number): string {
  const set = new Set<string | null | undefined>();
  set.add("s" + n);
  set.add(undefined);
  set.add(null);
  set.add("last");
  let result = "";
  for (const v of set) result += spell(v) + "|";
  for (const v of set.values()) result += spell(v) + "|";
  for (const v of set.keys()) result += spell(v) + "|";
  for (const [k, v] of set.entries()) result += spell(k) + "=" + spell(v) + "|";
  set.forEach((v, k) => { result += spell(k) + "=" + spell(v) + "|"; });
  for (const v of [...set]) result += spell(v) + "|";
  for (const v of Array.from(set)) result += spell(v) + "|";
  for (const [k, v] of [...set.entries()]) result += spell(k) + "=" + spell(v) + "|";
  for (const [k, v] of Array.from(set.entries())) result += spell(k) + "=" + spell(v) + "|";
  for (const v of [...set.values()]) result += spell(v) + "|";
  for (const v of [...set.keys()]) result += spell(v) + "|";
  for (const v of Array.from(set.values())) result += spell(v) + "|";
  for (const v of Array.from(set.keys())) result += spell(v) + "|";
  return result;
}

export function setControl(n: number): string {
  const set = new Set<string>();
  set.add("s" + n);
  set.add("undefined");
  set.add("null");
  set.add("last");
  let result = "";
  for (const v of set) result += spell(v) + "|";
  for (const v of set.values()) result += spell(v) + "|";
  for (const v of set.keys()) result += spell(v) + "|";
  for (const [k, v] of set.entries()) result += spell(k) + "=" + spell(v) + "|";
  set.forEach((v, k) => { result += spell(k) + "=" + spell(v) + "|"; });
  for (const v of [...set]) result += spell(v) + "|";
  for (const v of Array.from(set)) result += spell(v) + "|";
  for (const [k, v] of [...set.entries()]) result += spell(k) + "=" + spell(v) + "|";
  for (const [k, v] of Array.from(set.entries())) result += spell(k) + "=" + spell(v) + "|";
  for (const v of [...set.values()]) result += spell(v) + "|";
  for (const v of [...set.keys()]) result += spell(v) + "|";
  for (const v of Array.from(set.values())) result += spell(v) + "|";
  for (const v of Array.from(set.keys())) result += spell(v) + "|";
  return result;
}
