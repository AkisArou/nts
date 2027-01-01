// A reaction typed for a `Point` on a promise of an `any` is given what the
// promise holds: the dictionary a parse built was read as a `Point`'s fields.
// The reaction stops the program by name.
//
// The control is the same reaction on a promise of an object the program made.
interface Point {
  x: number;
  y: number;
}
function load(text: string): any {
  return JSON.parse(text);
}
const made: any = { x: 1, y: 2 } satisfies Point;
Promise.resolve(made)
  .then((point: Point) => {
    observe("1", String(point.x));
    return load('{"x":1,"y":2}');
  })
  .then((point: Point) => {
    observe("1", String(point.x));
    done();
  });
