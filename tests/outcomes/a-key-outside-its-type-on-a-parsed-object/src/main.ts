// A typed `JSON.parse` reads the members its type names. The text has another
// one, in an object that another object holds, and only the text says so.
interface Point {
  x: number;
  y: number;
}
interface Shape {
  corners: Point[];
}
function missing(point: Point, key: string): boolean {
  return point[key as keyof Point] === undefined;
}
const shape = JSON.parse('{"corners":[{"x":1,"y":2,"z":3}]}') as Shape;
for (const corner of shape.corners) {
  observe("false", String(missing(corner, "x")));
  observe("false", String(missing(corner, "z")));
}
done();
