// The spread copies a field, and the wider object it holds is not copied: it
// still has `z`.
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
class Holder {
  at = new Point3();
}
const copy: { at: Point } = { ...new Holder() };
observe("false", String(missing(copy.at, "z")));
done();
