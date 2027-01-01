function describe(value: unknown): string {
  return value === null ? "null" : value === undefined ? "undefined" : String(value);
}

export async function nullable(n: number): Promise<string> {
  const values: (Promise<string> | null)[] = [Promise.resolve("a" + (n & 7)), null, Promise.resolve("b")];
  const seen: string[] = [];
  let assigned: unknown;
  for await (assigned of values) seen.push(describe(assigned));
  for await (const value of values) seen.push(describe(value));
  return seen.join(",");
}

export async function promises(n: number): Promise<string> {
  const values = [Promise.resolve("a" + (n & 7)), Promise.resolve("b")];
  const seen: string[] = [];
  for await (const value of values) seen.push(describe(value));
  return seen.join(",");
}
