// A value cast to a `Point` and held as an `any` again is still what it was: the
// second read trusted the first cast, and took a dictionary's storage for the
// fields. The read stops the program by name.
//
// The control is the same function given an object the program made.
interface Point {
  x: number;
  y: number;
}
interface Open {
  data: any;
}
function xOf(value: any): number {
  const kept: any = value as Point;
  return (kept as Point).x;
}
const made: Point = { x: 1, y: 2 };
observe("1", String(xOf(made)));
const untyped: Open = JSON.parse('{"data":{"x":1,"y":2}}');
observe("1", String(xOf(untyped.data)));
done();
