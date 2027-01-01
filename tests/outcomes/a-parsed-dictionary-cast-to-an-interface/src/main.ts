// `JSON.parse` into an `any` builds a dictionary, and a dictionary is not a
// `Point`: read as one, its storage was read as the fields, and the answer was
// garbage. The cast stops the program by name, as a cast of a value that is no
// dictionary to one does.
//
// The control parses the same text where a `Point` is wanted, which is the
// parser generated for `Point`.
interface Point {
  x: number;
  y: number;
}
const TEXT = '{"y":2,"x":1}';
function xOf(value: any): number {
  return (value as Point).x;
}
const control: Point = JSON.parse(TEXT);
observe("1", String(control.x));
observe("1", String(xOf(JSON.parse(TEXT))));
done();
