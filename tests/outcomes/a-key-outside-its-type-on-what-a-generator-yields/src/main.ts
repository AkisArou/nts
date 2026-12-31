// A generator of the narrower type yields the wider object.
class Point {
  x = 1;
  y = 2;
}
class Point3 extends Point {
  z = 3;
}
function missing(point: Point, key: string): boolean {
  return point[key as keyof Point] === undefined;
}
function* points(): Generator<Point> {
  yield new Point3();
}
for (const point of points()) observe("false", String(missing(point, "z")));
done();
