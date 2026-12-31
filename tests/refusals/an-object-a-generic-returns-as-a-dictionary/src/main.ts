// expect: an object with fields returned by `keyed<
//
// The reverse of `a-dictionary-a-generic-returns-as-an-object`: the generic
// returns an object laid out as fields under a type that is a dictionary where
// `K` is `string`, and the caller looks its key up in it. It crashed.
function keyed<T extends object, K extends string>(of: T, _keys: K[]): { [P in K]: string } {
  return of as { [P in K]: string };
}
export function named(name: string, keys: string[]): string {
  const found = keyed({ name }, keys);
  let out = "";
  for (const key of keys) out += found[key];
  return out;
}
