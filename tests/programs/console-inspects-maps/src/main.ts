export function reinsertion(n: number): void {
  const values = new Map<string, number>();
  values.set("first", n);
  values.set("second", 2);
  values.delete("first");
  values.set("first", 3);
  console.log(values);
}

export function reinsertionControl(): void {
  console.log("Map(2) { 'second' => 2, 'first' => 3 }");
}

interface NodeWithMap {
  entries: Map<string, NodeWithMap>;
}

export function circular(n: number): void {
  const entries = new Map<string, NodeWithMap>();
  const root: NodeWithMap = { entries };
  entries.set(n > 0 ? "forward" : "back", root);
  console.log(entries);
}

export function circularControl(n: number): void {
  const key = n > 0 ? "forward" : "back";
  console.log(`<ref *1> Map(1) { '${key}' => { entries: [Circular *1] } }`);
}

export function mapInRecord(n: number): void {
  const entries = new Map<string, Set<number>>();
  const values = new Set<number>();
  values.add(n);
  entries.set("values", values);
  console.log({ entries });
}

export function mapInRecordControl(n: number): void {
  // A nested leaf stays on the same line. Print its scalar with console's
  // number spelling so the control also covers -0, infinity and NaN.
  console.log("{ entries: Map(1) { 'values' => Set(1) {", n === 0 ? 0 : n, "} } }");
}

export function mapDepth(n: number): void {
  const entries = new Map<string, number>();
  const empty = new Map<string, number>();
  entries.set("live", n);
  console.log([[[entries]], [[empty]]]);
}

export function mapDepthControl(): void {
  console.log("[ [ [ [Map] ] ], [ [ Map(0) {} ] ] ]");
}
