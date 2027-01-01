export function distinct(n: number): number {
  const values = new Set<number>();
  values.add(n);
  values.add(n);
  console.log(values);
  return n;
}

export function distinctControl(n: number): number {
  console.log("Set(1) {", n === 0 ? 0 : n, "}");
  return n;
}

export function nested(n: number): number {
  const items = new Set<{ value: number }>();
  items.add({ value: n });
  console.log([items]);
  return n;
}

export function nestedControl(n: number): number {
  console.log("[ Set(1) { { value:", n, "} } ]");
  return n;
}

export function truncated(): number {
  const items = new Set<number>();
  for (let i = 0; i < 101; ++i) items.add(i);
  console.log(items);
  return 0;
}

export function truncatedControl(): number {
  let text = "Set(101) {";
  for (let i = 0; i < 100; ++i) text += `\n  ${i},`;
  console.log(text + "\n  ... 1 more item\n}");
  return 0;
}

export function circular(): number {
  interface NodeWithSet {
    items: Set<NodeWithSet>;
  }
  const items = new Set<NodeWithSet>();
  const owner: NodeWithSet = { items };
  items.add(owner);
  console.log(items);
  return 0;
}

export function circularControl(): number {
  console.log("<ref *1> Set(1) { { items: [Circular *1] } }");
  return 0;
}

export function empty(): number {
  console.log(new Set());
  return 0;
}

export function emptyControl(): number {
  console.log("Set(0) {}");
  return 0;
}
