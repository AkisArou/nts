// The object is made in the function that reads it, at a class wider than the
// type it is held at. Its own keys name a field that type leaves out, and the
// object has a value there, so the program stops by name instead of answering
// `undefined`. In `a-key-outside-its-type-names-a-wider-objects-field` the
// object arrives as an argument.
class Point {
  x = 1;
  y = 2;
}
class Point3 extends Point {
  z = 3;
}
function missing(): string {
  const point: Point = new Point3();
  let out = "";
  for (const key of Object.keys(point) as (keyof Point)[]) out += `${key}:${point[key] === undefined} `;
  return out;
}
observe("x:false y:false z:false ", missing());
done();
