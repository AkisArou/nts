// The wider object arrives through `??=`.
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
let point: Point | undefined;
point ??= new Point3();
observe("false", String(missing(point, "z")));
done();
