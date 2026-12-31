// A key whose type lists two fields arrives through a cast as the name of a
// method. The object has a value there, which the access has no field for, so
// the program stops by name instead of answering `undefined`.
//
// `a-key-outside-its-type-names-a-method-control` asks for a name nothing has.
class Box {
  left = 1;
  right = 2;
  secret(): number {
    return 3;
  }
}
const box = new Box();
const asked: string[] = ["left", "secret"];
const seen = (asked as ("left" | "right")[]).map((key) => String(box[key] === undefined));
observe("false,false", seen.join());
done();
