// The control of `a-field-read-by-a-key-held-in-a-variable`: the same reads
// with the name written at each, which compiled all along.

interface Options {
  readableHighWaterMark?: number;
  writableHighWaterMark?: number;
}

export function readMark(readable: boolean, size: number): number {
  const options: Options = readable ? { readableHighWaterMark: size } : { writableHighWaterMark: size };
  return (size > 2 ? options.readableHighWaterMark : options["writableHighWaterMark"]) ?? -1;
}

const widths: Record<"left" | "right" | "top", number> = { left: 1, right: 2.5, top: -3 };

export function sum(times: number): number {
  let total = 0;
  for (let i = 0; i < 9 && i < times; i++) total += widths.left * i + widths.right * i + widths.top * i;
  return total;
}

interface Point { x: number; y: number }
class Plain implements Point { x = 1; y = 2; }
class Tagged implements Point { tag = "t"; y = 20; x = 10; }
function along(p: Point, first: boolean): number {
  return first ? p.x : p["y"];
}
console.log(along(new Plain(), true) + along(new Plain(), false) * 100);
console.log(along(new Tagged(), true) + along(new Tagged(), false) * 100);
