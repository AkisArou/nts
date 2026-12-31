// The wider object is an entry of a `Set` of the narrower type.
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
for (const point of new Set<Point>([new Point3()])) observe("false", String(missing(point, "z")));
done();
