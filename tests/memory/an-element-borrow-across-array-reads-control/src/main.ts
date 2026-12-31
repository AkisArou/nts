function read(items: string[], needle: string, index: number, again: number): number {
  if (again > 0) return read(items, needle, index, again - 1);
  const held = items[index];
  const last = items.at(-1);
  const included = items.includes(needle);
  const found = items.indexOf(needle);
  items[index] = "replaced";
  const copied = items;
  const joined = items.join(",");
  return held.length + (last?.length ?? 0) + Number(included) + found
    + copied.length + joined.length;
}

export function work(n: number): number {
  const text = "item" + n;
  return read([text, "end"], "end", 0, 1);
}
