// The control: every name asked for is one both objects have, or neither.
interface Point {
  x: number;
}
const plain: Point = { x: 1 };
const drawn: Point = { x: 2, get late() { return 3; } } as Point;
const asked = ["x", "missing"];
observe("truefalse,truefalse", [plain, drawn].map((point) => asked.map((key) => String(Object.hasOwn(point, key))).join("")).join());
done();
