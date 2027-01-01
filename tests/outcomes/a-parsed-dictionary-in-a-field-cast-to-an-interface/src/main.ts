// An untyped `JSON.parse` kept in an `any` field and cast where it is read: it
// is written into no typed place, so it is a dictionary, and the cast stops by
// name.
//
// The control is a field of the type itself, which the parse is written into.
interface Point {
  x: number;
  y: number;
}
const TEXT = '{"x":1,"y":2}';
const held: { point: Point; open: any } = { point: JSON.parse(TEXT), open: 0 };
observe("1", String(held.point.x));
held.open = JSON.parse(TEXT);
observe("1", String((held.open as Point).x));
done();
