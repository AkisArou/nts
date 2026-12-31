// The same as `a-key-outside-its-type-on-a-wider-object-made-here` without a
// class: the default after `??` must not stand in for a field the object has.
interface Point {
  x: number;
  y: number;
}
function total(): string {
  const wide = { x: 1, y: 2, z: 3 };
  const point: Point = wide;
  let sum = 0;
  for (const key of Object.keys(point) as (keyof Point)[]) sum += point[key] ?? 100;
  return `${sum}`;
}
observe("6", total());
done();
