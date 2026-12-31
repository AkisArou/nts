// The control of the fixtures named `a-key-outside-its-type-on-...`: no type of
// the program has every member of `Point` and a `z`, so a `Point` made here or
// handed over has none and the read is `undefined`. The program does have a `z`
// elsewhere, and a copy, neither of which can be a `Point`.
class Point {
  x = 1;
  y = 2;
}
class Label {
  text = "a";
  size = 3;
}
class Wider extends Label {
  z = 3;
}
interface Size {
  width: number;
  height: number;
}
function missing(point: Point, key: string): boolean {
  return point[key as keyof Point] === undefined;
}
function missingHere(key: string): boolean {
  const point: Point = new Point();
  return point[key as keyof Point] === undefined;
}
function ask(key: string, point: Point = new Point()): string {
  return String(missing(point, key));
}
const size: Size = { width: 1, height: 2 };
const copy = { ...size };
observe("false", String(missingHere("x")));
observe("true", String(missingHere("z")));
observe("false", ask("y"));
observe("true", ask("z"));
observe("6", String(new Wider().z + copy.width + copy.height));
done();
