// `Record<string, Point>` cast from an untyped `JSON.parse`: the outer object
// is the dictionary it is claimed to be, and each entry is a dictionary too,
// not a `Point`. Reading an entry as one stops by name; it read the entry's
// storage as the fields.
//
// The control parses the same text where a `Record<string, Point>` is wanted.
interface Point {
  x: number;
  y: number;
}
const TEXT = '{"a":{"y":2,"x":1}}';
function xOf(value: unknown): number {
  const table = value as Record<string, Point>;
  return table["a"].x;
}
const control: Record<string, Point> = JSON.parse(TEXT);
observe("1", String(control["a"].x));
observe("1", String(xOf(JSON.parse(TEXT))));
done();
