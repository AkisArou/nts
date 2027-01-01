export function distinct(n: number): void {
  const values = new Set<number>();
  values.add(n);
  values.add(n);
  console.log(values);
}

export function distinctControl(n: number): void {
  console.log("Set(1) {", n === 0 ? 0 : n, "}");
}

export function nested(n: number): void {
  const items = new Set<{ value: number }>();
  items.add({ value: n });
  console.log([items]);
}

export function nestedControl(n: number): void {
  console.log("[ Set(1) { { value:", n, "} } ]");
}

export function truncated(): void {
  const items = new Set<number>();
  for (let i = 0; i < 101; ++i) items.add(i);
  console.log(items);
}

export function truncatedControl(): void {
  let text = "Set(101) {";
  for (let i = 0; i < 100; ++i) text += `\n  ${i},`;
  console.log(text + "\n  ... 1 more item\n}");
}

export function circular(): void {
  interface NodeWithSet {
    items: Set<NodeWithSet>;
  }
  const items = new Set<NodeWithSet>();
  const owner: NodeWithSet = { items };
  items.add(owner);
  console.log(items);
}

export function circularControl(): void {
  console.log("<ref *1> Set(1) { { items: [Circular *1] } }");
}
