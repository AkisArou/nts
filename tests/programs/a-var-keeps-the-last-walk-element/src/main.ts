function map(mode: number): Map<number | undefined, string | undefined> {
  const values = new Map<number | undefined, string | undefined>();
  if (mode !== 0) {
    values.set(3, "first");
    values.set(7, "last");
  }
  return values;
}

export function mapValues(mode: number): string {
  for (var value of map(mode).values()) {
    if (mode === 1) break;
    continue;
  }
  return typeof value === "undefined" ? "empty" : value;
}

export function readInside(mode: number): string {
  let last = "empty";
  for (var value of map(mode).values()) {
    last = value ?? "empty";
    if (mode === 1) break;
    continue;
  }
  return last;
}

export function mapKeys(mode: number): number {
  for (var key of map(mode).keys()) {
    if (mode === 1) break;
  }
  return typeof key === "undefined" ? -1 : key;
}

export function mapEntries(mode: number): string {
  for (var [key, value] of map(mode).entries()) {
    if (mode === 1) break;
  }
  return (typeof key === "undefined" ? -1 : key) + ":" + (typeof value === "undefined" ? "empty" : value);
}

export function mapDefault(mode: number): string {
  for (var [key, value] of map(mode)) {
    if (mode === 1) break;
  }
  return (typeof key === "undefined" ? -1 : key) + ":" + (typeof value === "undefined" ? "empty" : value);
}

export function setValues(mode: number): string {
  const values = new Set<string | undefined>();
  if (mode !== 0) {
    values.add("first");
    values.add("last");
  }
  for (var value of values) {
    if (mode === 1) break;
  }
  return typeof value === "undefined" ? "empty" : value;
}

function* words(mode: number): Generator<string | undefined> {
  if (mode !== 0) {
    yield "first";
    yield "last";
  }
}

export function generatorValues(mode: number): string {
  for (var value of words(mode)) {
    if (mode === 1) break;
  }
  return typeof value === "undefined" ? "empty" : value;
}

export function arrayValues(mode: number): string {
  const values: (string | undefined)[] = mode === 0 ? [] : ["first", "last"];
  for (var value of values) {
    if (mode === 1) break;
  }
  return typeof value === "undefined" ? "empty" : value;
}

export function stringValues(mode: number): string {
  var value = "empty";
  for (var value of mode === 0 ? "" : "ab") {
    if (mode === 1) break;
  }
  return typeof value === "undefined" ? "empty" : value;
}

export function priorValue(mode: number): string {
  const values = new Map<number, string>();
  if (mode !== 0) {
    values.set(3, "first");
    values.set(7, "last");
  }
  var value = "prior";
  for (var value of values.values()) {
    value = value + "!";
    if (mode === 1) break;
  }
  return value;
}

export function nested(mode: number): string {
  for (var value of map(mode).values()) {
    const inner: (string | undefined)[] = ["nested"];
    for (var value of inner) {}
    if (mode === 1) break;
  }
  return typeof value === "undefined" ? "empty" : value;
}

export function capturedVar(mode: number): string {
  let first = () => "empty";
  let last = () => "empty";
  let atFirst = true;
  for (var value of map(mode).values()) {
    if (atFirst) first = () => value ?? "empty";
    last = () => value ?? "empty";
    atFirst = false;
  }
  return first() + ":" + last();
}

export function capturedLet(mode: number): string {
  let first = () => "empty";
  let last = () => "empty";
  let atFirst = true;
  for (let value of map(mode).values()) {
    if (atFirst) first = () => value ?? "empty";
    last = () => value ?? "empty";
    atFirst = false;
  }
  return first() + ":" + last();
}

export function beforeWalk(mode: number): string {
  const old = typeof value;
  for (var value of map(mode).values()) {}
  return old + ":" + (typeof value === "undefined" ? "empty" : value);
}

export function skippedWalk(mode: number): string {
  if (mode !== 0) {
    for (var value of map(mode).values()) {}
  }
  return typeof value === "undefined" ? "empty" : value;
}

export function lazyAndNarrowed(mode: number): string {
  let values: Map<number, string | undefined> | undefined;
  values ??= new Map<number, string | undefined>();
  if (mode !== 0) values.set(3, mode === 1 ? undefined : "last");
  for (var value of values.values()) {}
  return value === undefined ? "empty" : value;
}
