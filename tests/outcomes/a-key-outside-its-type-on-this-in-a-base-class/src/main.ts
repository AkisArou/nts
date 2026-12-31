// `this` in a method of the base class is an object of the derived one.
class Point {
  x = 1;
  y = 2;
  missing(key: string): boolean {
    return this[key as "x" | "y"] === undefined;
  }
}
class Point3 extends Point {
  z = 3;
}
observe("false", String(new Point3().missing("z")));
done();
