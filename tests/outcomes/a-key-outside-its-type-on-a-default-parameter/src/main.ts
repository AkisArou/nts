// The wider object arrives as a parameter's default. Whether it does is not a
// question for the flows the compiler records, which left this one out and let
// the read answer `undefined`: a type with every member of `Point` may be behind
// a `Point`.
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
function ask(point: Point = new Point3()): string {
  return String(missing(point, "z"));
}
observe("false", ask());
done();
