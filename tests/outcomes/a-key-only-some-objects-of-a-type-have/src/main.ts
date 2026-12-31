// Two literals are made as `Point`, and an assertion lets one of them write a
// getter `Point` does not name. The object does not say which literal made it,
// so asking either for that name stops the program by name.
//
// `a-key-only-some-objects-of-a-type-have-control` asks for a name both have.
interface Point {
  x: number;
}
const plain: Point = { x: 1 };
const drawn: Point = { x: 2, get late() { return 3; } } as Point;
const asked = ["x", "late"];
observe("truefalse,truetrue", [plain, drawn].map((point) => asked.map((key) => String(Object.hasOwn(point, key))).join("")).join());
done();
