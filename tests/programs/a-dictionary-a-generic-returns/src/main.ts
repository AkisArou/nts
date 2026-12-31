// A generic that builds a dictionary and returns it under a type its copy has
// no layout for. The callers here read it as a dictionary, compare it, or drop
// it, all of which a dictionary answers.
//
// The control of `tests/refusals/a-dictionary-a-generic-returns-as-an-object`,
// where a caller reads a field of it.
let made = 0;
function lengths<T extends object>(of: T): Partial<{ [K in keyof T]: number }> {
  const out: Record<string, unknown> = {};
  for (const key of Object.keys(of)) out[key] = key.length;
  made += 1;
  return out as Partial<{ [K in keyof T]: number }>;
}
function counted<T extends object>(of: T): Record<string, number> {
  const out: Record<string, number> = {};
  for (const key of Object.keys(of)) out[key] = key.length;
  return out;
}

lengths({ name: "a" });
const kept = lengths({ name: "a", size: 2 });
console.log(`${typeof kept} ${kept === undefined} ${made}`);
const found = counted({ name: "a", size: 2, id: 1 });
for (const key of ["name", "id", "size"]) console.log(`${key} ${found[key]}`);
console.log(Object.keys(found).join());
