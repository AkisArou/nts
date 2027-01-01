// A member both types of a union hold in the same slot is read there without
// asking which it is, and a dictionary from an untyped part of a text has no
// slots. The read stops the program by name.
//
// The control is one of the two that the program made.
interface Circle {
  kind: "circle";
  radius: number;
}
interface Square {
  kind: "square";
  name: string;
}
interface Open {
  payload: unknown;
}
function kindOf(shape: Circle | Square): string {
  return shape.kind;
}
const made: Square = { kind: "square", name: "s" };
observe("square", kindOf(made));
const message: Open = JSON.parse('{"payload":{"kind":"circle","radius":2}}');
observe("circle", kindOf(message.payload as Circle | Square));
done();
