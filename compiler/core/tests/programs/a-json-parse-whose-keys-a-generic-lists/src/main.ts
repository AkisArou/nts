// A generic lists the keys of whatever it is given, so every parsed type's keys
// are checked, a nested one's too. Node checks nothing and cannot be the
// oracle. Run by `compiler/codegen/c/tests/execute.rs` and
// `compiler/codegen/jvm/tests/execute.rs`.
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
    console.log("parsed " + keysOf(shape));
  } catch (error) {
    if (error instanceof TypeError) console.log("TypeError: " + error.message);
    else console.log("other");
  }
  return n;
}
