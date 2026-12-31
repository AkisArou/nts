// expect: a table returned by `lengths<
//
// The generic builds a dictionary and asserts it to `Partial<...>` of its own
// type parameter. Its copy has no layout for that type and returns the value
// as it is; the caller has one, `{ name: number }`, and reads `name` at an
// offset the dictionary does not have. It crashed on C, LLVM and the JVM,
// while the same assertion outside a generic was refused.
//
// Control: `tests/programs/a-dictionary-a-generic-returns`, whose callers read
// the result as the dictionary it is, or read no member of it.
function lengths<T extends object>(of: T): Partial<{ [K in keyof T]: number }> {
  const out: Record<string, unknown> = {};
  for (const key of Object.keys(of)) out[key] = key.length;
  return out as Partial<{ [K in keyof T]: number }>;
}
export function nameLength(name: string): number {
  return lengths({ name }).name ?? 0;
}
