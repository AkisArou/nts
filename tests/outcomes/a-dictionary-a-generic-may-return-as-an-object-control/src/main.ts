// The control of `a-dictionary-a-generic-may-return-as-an-object`: the path
// taken returns `undefined`, which the caller's read answers for.
function lengths<T extends object>(of: T, wanted: boolean): Partial<{ [K in keyof T]: number }> | undefined {
  if (!wanted) return undefined;
  const out: Record<string, unknown> = {};
  for (const key of Object.keys(of)) out[key] = key.length;
  return out as Partial<{ [K in keyof T]: number }>;
}
observe("undefined", String(lengths({ name: "a" }, false)?.name));
done();
