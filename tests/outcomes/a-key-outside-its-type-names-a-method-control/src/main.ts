// The control: the second key names nothing, so its read is `undefined`.
class Box {
  left = 1;
  right = 2;
  secret(): number {
    return 3;
  }
}
const box = new Box();
const asked: string[] = ["left", "missing"];
const seen = (asked as ("left" | "right")[]).map((key) => String(box[key] === undefined));
observe("false,true", seen.join());
done();
