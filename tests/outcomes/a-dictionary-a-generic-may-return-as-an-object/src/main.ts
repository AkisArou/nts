// A generic that returns a dictionary on one path and `undefined` on the other,
// under a type the caller reads as an object with fields. The path taken here
// returns the dictionary, so the program stops by name; it crashed.
//
// `a-dictionary-a-generic-may-return-as-an-object-control` takes the other path.
function lengths<T extends object>(of: T, wanted: boolean): Partial<{ [K in keyof T]: number }> | undefined {
  if (!wanted) return undefined;
  const out: Record<string, unknown> = {};
  for (const key of Object.keys(of)) out[key] = key.length;
  return out as Partial<{ [K in keyof T]: number }>;
}
observe("4", String(lengths({ name: "a" }, true)?.name));
done();
