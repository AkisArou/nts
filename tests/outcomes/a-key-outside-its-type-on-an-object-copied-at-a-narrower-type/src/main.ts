// A spread copies `z` in JavaScript. The copy is laid out at the type it is held
// at, which does not name `z`, and nothing in the object says that one was left
// behind: a name the type does not list stops instead of answering `undefined`.
interface Point {
  x: number;
  y: number;
}
function missing(point: Point, key: string): boolean {
  return point[key as keyof Point] === undefined;
}
const wide = { x: 1, y: 2, z: 3 };
const copy: Point = { ...wide };
observe("false", String(missing(copy, "x")));
observe("false", String(missing(copy, "z")));
done();
