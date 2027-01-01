// A `Record<string, number>` read by its own parser is a dictionary as one of
// the untyped tree is, and no `Point`: cast to one, its storage was read as the
// fields. The cast stops the program by name.
//
// The control parses the same text as a `Point`.
interface Point {
  x: number;
  y: number;
}
const TEXT = '{"x":1,"y":2}';
const control: Point = JSON.parse(TEXT);
observe("3", String(control.x + control.y));
const table: Record<string, number> = JSON.parse(TEXT);
const point = table as unknown as Point;
observe("3", String(point.x + point.y));
done();
