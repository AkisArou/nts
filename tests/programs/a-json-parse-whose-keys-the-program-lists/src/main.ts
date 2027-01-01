// A typed `JSON.parse` whose objects' keys the program lists: a layout keeps
// neither the text's order nor a key the type does not declare, so the reader
// checks that the text has the type's own keys in the type's order, and what
// is listed is what node lists. Before the check, every parse here was refused.
//
// A text with another key, or another order, is a `TypeError`: node is not the
// oracle for that, and the C and JVM execute tests assert it over
// `compiler/core/tests/programs/a-json-parse-names-what-a-wider-type-mismatches`.
//
// The control is `unlisted`: nothing lists a `Point`'s keys, so its text may
// have any order and any others.

interface Row {
  id: number;
  name: string;
  tags: string[];
}

function amount(n: number): number {
  return Number.isFinite(n) ? n : 0;
}

export function roundTrip(n: number): string {
  const row: Row = { id: amount(n), name: "é\n", tags: ["a", "b"] };
  const copy: Row = JSON.parse(JSON.stringify(row));
  copy.tags.push("c");
  return JSON.stringify(row) + JSON.stringify(copy);
}

export function inOrder(n: number): string {
  const row: Row = JSON.parse('{"id":' + amount(n) + ',"name":"x","tags":[]}');
  let out = Object.keys(row).join(",");
  for (const key in row) out += " " + key;
  return out + JSON.stringify({ ...row, more: 1 });
}

// A key met again keeps the place it was first met in, and its last value.
export function repeated(n: number): string {
  const row: Row = JSON.parse('{"id":1,"name":"x","tags":[],"id":' + amount(n) + "}");
  return JSON.stringify(row);
}

interface Partly {
  first: number;
  second?: string;
  third?: number | null;
}
function has(value: Partly): string {
  return Object.keys(value).join(",") + " " + ("second" in value) + ("third" in value) + JSON.stringify(value);
}
export function absent(n: number): string {
  const whole: Partly = JSON.parse('{"first":1,"second":"s","third":null}');
  const some: Partly = JSON.parse('{"first":' + amount(n) + ',"third":3}');
  const one: Partly = JSON.parse('{"first":2}');
  return has(whole) + has(some) + has(one);
}

// Names that are array indices are listed first and ascending, wherever the
// text has them.
interface Indexed {
  b: number;
  2: number;
  a: number;
  1: number;
}
export function indexed(n: number): string {
  const value: Indexed = JSON.parse('{"b":1,"2":' + amount(n) + ',"a":3,"1":4}');
  return Object.keys(value).join(",") + JSON.stringify(value);
}

interface Point {
  x: number;
  y: number;
}
export function unlisted(n: number): string {
  const point: Point = JSON.parse('{"y":2,"extra":[1],"x":' + amount(n) + "}");
  return point.x + "," + point.y;
}
