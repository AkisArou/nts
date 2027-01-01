export function reinsertion(n: number): number {
  const values = new Map<string, number>();
  values.set("first", n);
  values.set("second", 2);
  values.delete("first");
  values.set("first", 3);
  console.log(values);
  return n;
}

export function reinsertionControl(): number {
  console.log("Map(2) { 'second' => 2, 'first' => 3 }");
  return 0;
}

interface NodeWithMap {
  entries: Map<string, NodeWithMap>;
}

export function circular(n: number): number {
  const entries = new Map<string, NodeWithMap>();
  const root: NodeWithMap = { entries };
  entries.set(n > 0 ? "forward" : "back", root);
  console.log(entries);
  return n;
}

export function circularControl(n: number): number {
  const key = n > 0 ? "forward" : "back";
  console.log(`<ref *1> Map(1) { '${key}' => { entries: [Circular *1] } }`);
  return n;
}

export function mapInRecord(n: number): number {
  const entries = new Map<string, Set<number>>();
  const values = new Set<number>();
  values.add(n);
  entries.set("values", values);
  console.log({ entries });
  return n;
}

export function mapInRecordControl(n: number): number {
  // A nested leaf stays on the same line. Print its scalar with console's
  // number spelling so the control also covers -0, infinity and NaN.
  console.log("{ entries: Map(1) { 'values' => Set(1) {", n === 0 ? 0 : n, "} } }");
  return n;
}

export function mapDepth(n: number): number {
  const entries = new Map<string, number>();
  const empty = new Map<string, number>();
  entries.set("live", n);
  console.log([[[entries]], [[empty]]]);
  return n;
}

export function mapDepthControl(): number {
  console.log("[ [ [ [Map] ] ], [ [ Map(0) {} ] ] ]");
  return 0;
}

export function empty(): number {
  console.log(new Map());
  return 0;
}

export function emptyControl(): number {
  console.log("Map(0) {}");
  return 0;
}

export function wrappedNullable(n: number): number {
  const values = new Map<string, string | null>();
  values.set("key", n > 0 ? "text" : null);
  console.log(values as unknown);
  return n;
}

export function wrappedNullableControl(n: number): number {
  console.log(n > 0 ? "Map(1) { 'key' => 'text' }" : "Map(1) { 'key' => null }");
  return n;
}
