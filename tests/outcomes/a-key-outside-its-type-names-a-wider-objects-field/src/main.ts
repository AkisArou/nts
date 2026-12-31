// The key names a field of the object's own class that the type it is read
// through leaves out. The object has a value there, so the program stops by name
// instead of answering `undefined`.
interface Narrow {
  a: number;
  b: number;
}
class Wide implements Narrow {
  z = 9;
  b = 2;
  a = 1;
}
function missing(narrow: Narrow, key: keyof Narrow): boolean {
  return narrow[key] === undefined;
}
const wide: Narrow = new Wide();
const asked: string[] = ["a", "z"];
observe("false,false", (asked as (keyof Narrow)[]).map((key) => String(missing(wide, key))).join());
done();
