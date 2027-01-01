// A generic observer can list both the root object's keys and nested keys.

interface Point {
  x: number;
  y: number;
}
interface Shape {
  corners: Point[];
}
function keysOf<U extends object>(value: U): string {
  return Object.keys(value).join(",");
}

export function report(n: number): number {
  const text = n === 0 ? '{"corners":[{"x":1,"y":2}]}' : n === 1 ? '{"corners":[],"z":1}' : '{"corners":[{"y":2,"x":1}]}';
  try {
    const shape: Shape = JSON.parse(text);
    const nested = shape.corners.length === 0 ? "" : " " + keysOf(shape.corners[0]);
    console.log("parsed " + keysOf(shape) + nested);
  } catch (error) {
    if (error instanceof TypeError) console.log("TypeError: " + error.message);
    else console.log("other");
  }
  return n;
}
