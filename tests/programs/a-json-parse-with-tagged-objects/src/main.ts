interface Circle { kind: "circle" | "disk"; radius: number }
interface Rectangle { kind: "rectangle"; width: number; height: number }
type Figure = Circle | Rectangle;
interface Drawing { figure: Figure }

export function area(n: number): number {
  const text = n < 0
    ? '{"figure":{"radius":3,"kind":"d\\u0069sk"}}'
    : '{"figure":{"kind":"circle","width":2,"height":3,"kind":"rectangle"}}';
  const drawing: Drawing = JSON.parse(text);
  const figure = drawing.figure;
  if (figure.kind === "rectangle") return figure.width * figure.height;
  return figure.radius * figure.radius;
}

type Numeric = { kind: 1; x: number } | { kind: 2; y: number };
export function numeric(n: number): number {
  const value: Numeric = JSON.parse(n < 0 ? '{"kind":1,"x":4}' : '{"kind":2,"y":7}');
  return value.kind === 1 ? value.x : value.y;
}

export function control(): number {
  const rectangle: Rectangle = JSON.parse('{"kind":"circle","width":2,"height":3,"kind":"rectangle"}');
  return rectangle.width * rectangle.height;
}
