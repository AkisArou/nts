// JSON writes no instance of a class, so a `Box | string` parsed from an object
// text holds a dictionary. A `typeof` that rules the string out leaves the
// class, and the class's field was read out of the dictionary's storage. The
// read stops the program by name.
//
// The controls are the string, and an instance the program made.
class Box {
  size = 3;
}
function sizeOf(value: Box | string): number {
  return typeof value === "string" ? value.length : value.size;
}
observe("3", String(sizeOf(new Box())));
observe("2", String(sizeOf(JSON.parse('"ab"'))));
observe("4", String(sizeOf(JSON.parse('{"size":4}'))));
done();
